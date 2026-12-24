use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{NSObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{
    NSData, NSError, NSHTTPCookieAcceptPolicy, NSHTTPURLResponse, NSMutableURLRequest, NSObjectProtocol, NSString, NSURL, NSURLRequest,
    NSURLRequestCachePolicy, NSURLResponse, NSURLSession, NSURLSessionConfiguration, NSURLSessionDataDelegate, NSURLSessionDataTask,
    NSURLSessionDelegate, NSURLSessionResponseDisposition, NSURLSessionTask, NSURLSessionTaskDelegate,
};

use super::{Exchange, Head, HttpsError, Sink};

const NS_URL_ERROR_CANCELLED: isize = -999;
const NS_URL_ERROR_TIMED_OUT: isize = -1001;
const POLL: Duration = Duration::from_millis(100);

enum Message {
    Head(Head),
    Data(Vec<u8>),
    Done(Option<(isize, String)>),
}

pub(crate) struct Ivars {
    sender: Mutex<Sender<Message>>,
}

impl Ivars {
    fn send(&self, message: Message) {
        let sender = self.sender.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = sender.send(message);
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "OrbweaveHttpsDelegate"]
    #[ivars = Ivars]
    pub(crate) struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSURLSessionDelegate for Delegate {}

    unsafe impl NSURLSessionTaskDelegate for Delegate {
        #[unsafe(method(URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:))]
        fn will_redirect(
            &self,
            _session: &NSURLSession,
            _task: &NSURLSessionTask,
            _response: &NSHTTPURLResponse,
            _request: &NSURLRequest,
            completion: &block2::DynBlock<dyn Fn(*mut NSURLRequest)>,
        ) {
            completion.call((std::ptr::null_mut(),));
        }

        #[unsafe(method(URLSession:task:didCompleteWithError:))]
        fn did_complete(&self, _session: &NSURLSession, _task: &NSURLSessionTask, error: Option<&NSError>) {
            let failure = error.map(|e| (e.code(), e.localizedDescription().to_string()));
            self.ivars().send(Message::Done(failure));
        }
    }

    unsafe impl NSURLSessionDataDelegate for Delegate {
        #[unsafe(method(URLSession:dataTask:didReceiveResponse:completionHandler:))]
        fn did_receive_response(
            &self,
            _session: &NSURLSession,
            _task: &NSURLSessionDataTask,
            response: &NSURLResponse,
            completion: &block2::DynBlock<dyn Fn(NSURLSessionResponseDisposition)>,
        ) {
            self.ivars().send(Message::Head(head_of(response)));
            completion.call((NSURLSessionResponseDisposition::Allow,));
        }

        #[unsafe(method(URLSession:dataTask:didReceiveData:))]
        fn did_receive_data(&self, _session: &NSURLSession, _task: &NSURLSessionDataTask, data: &NSData) {
            self.ivars().send(Message::Data(data.to_vec()));
        }
    }
);

impl Delegate {
    fn new(sender: Sender<Message>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars { sender: Mutex::new(sender) });
        unsafe { msg_send![super(this), init] }
    }
}

fn head_of(response: &NSURLResponse) -> Head {
    let Some(http) = response.downcast_ref::<NSHTTPURLResponse>() else {
        return Head { status: 0, headers: Vec::new(), final_url: String::new() };
    };
    let (keys, values) = http.allHeaderFields().to_vecs();
    let headers = keys
        .iter()
        .zip(values.iter())
        .filter_map(|(k, v)| {
            let name = k.downcast_ref::<NSString>()?.to_string().to_ascii_lowercase();
            let value = v.downcast_ref::<NSString>()?.to_string();
            Some((name, value))
        })
        .collect();
    let final_url = response.URL().and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
    Head { status: u16::try_from(http.statusCode()).unwrap_or(0), headers, final_url }
}

fn session(delegate: &Delegate, timeout: Duration) -> Retained<NSURLSession> {
    let config = NSURLSessionConfiguration::ephemeralSessionConfiguration();
    config.setRequestCachePolicy(NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData);
    config.setURLCache(None);
    config.setHTTPShouldSetCookies(false);
    config.setHTTPCookieAcceptPolicy(NSHTTPCookieAcceptPolicy::Never);
    config.setHTTPCookieStorage(None);
    config.setURLCredentialStorage(None);
    config.setTimeoutIntervalForRequest(timeout.as_secs_f64());
    unsafe { NSURLSession::sessionWithConfiguration_delegate_delegateQueue(&config, Some(ProtocolObject::from_ref(delegate)), None) }
}

fn request(exchange: &Exchange<'_>) -> Result<Retained<NSMutableURLRequest>, HttpsError> {
    let text = exchange.url.to_string();
    let url = NSURL::URLWithString(&NSString::from_str(&text)).ok_or_else(|| HttpsError::InvalidUrl(text.clone()))?;
    let request = NSMutableURLRequest::requestWithURL(&url);
    request.setHTTPMethod(&NSString::from_str("GET"));
    request.setCachePolicy(NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData);
    request.setTimeoutInterval(exchange.timeout.as_secs_f64());
    request.setHTTPShouldHandleCookies(false);
    for (name, value) in exchange.headers {
        request.setValue_forHTTPHeaderField(Some(&NSString::from_str(value)), &NSString::from_str(name));
    }
    Ok(request)
}

struct Running {
    session: Retained<NSURLSession>,
    task: Retained<NSURLSessionDataTask>,
    finished: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        if self.finished {
            self.session.finishTasksAndInvalidate();
        } else {
            self.task.cancel();
            self.session.invalidateAndCancel();
        }
    }
}

pub(crate) fn exchange(exchange: &Exchange<'_>, sink: &mut dyn Sink) -> Result<(), HttpsError> {
    let (sender, receiver): (Sender<Message>, Receiver<Message>) = channel();
    let delegate = Delegate::new(sender);
    let request = request(exchange)?;
    let session = session(&delegate, exchange.timeout);
    let task = session.dataTaskWithRequest(&request);
    let mut running = Running { session, task, finished: false };
    running.task.resume();
    let mut last_activity = Instant::now();
    let mut reading = true;
    loop {
        if exchange.cancelled() {
            return Err(HttpsError::Cancelled);
        }
        let message = match receiver.recv_timeout(POLL) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => {
                if last_activity.elapsed() > exchange.timeout + Duration::from_secs(5) {
                    return Err(HttpsError::Timeout);
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return Err(HttpsError::Network("the URL session ended early".into())),
        };
        last_activity = Instant::now();
        match message {
            Message::Head(head) => {
                if !sink.head(&head)? {
                    reading = false;
                    running.task.cancel();
                }
            }
            Message::Data(chunk) => {
                if reading {
                    sink.data(&chunk)?;
                }
            }
            Message::Done(None) => {
                running.finished = true;
                return Ok(());
            }
            Message::Done(Some((code, message))) => {
                running.finished = true;
                return match code {
                    NS_URL_ERROR_CANCELLED if !reading => Ok(()),
                    NS_URL_ERROR_CANCELLED => Err(HttpsError::Cancelled),
                    NS_URL_ERROR_TIMED_OUT => Err(HttpsError::Timeout),
                    _ => Err(HttpsError::Network(format!("{message} ({code})"))),
                };
            }
        }
    }
}
