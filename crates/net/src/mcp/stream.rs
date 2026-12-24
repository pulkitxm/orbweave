use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;

use super::era::{self, Protocol};
use super::hub::{self, Change, Filter};
use super::provider::{CallContext, Caller, ProgressSink, Transport};
use super::server::{Outcome, Server, progress_token};
use super::{LEGACY_VERSIONS, MAX_LINE_BYTES};
use crate::cancel::CancelFlag;
use crate::jsonrpc::{self, Error, Id, Message, Notification, Request};
use crate::sync::lock;

const MAX_IN_FLIGHT: usize = 256;
const POLL: Duration = Duration::from_millis(100);

pub(crate) struct Outbox<W> {
    writer: Mutex<W>,
    broken: AtomicBool,
}

impl<W: Write> Outbox<W> {
    fn new(writer: W) -> Self {
        Self { writer: Mutex::new(writer), broken: AtomicBool::new(false) }
    }

    pub(crate) fn send(&self, message: &Value) -> bool {
        if self.broken.load(Ordering::SeqCst) {
            return false;
        }
        let mut bytes = serde_json::to_vec(message).unwrap_or_default();
        bytes.push(b'\n');
        let mut writer = lock(&self.writer);
        let ok = writer.write_all(&bytes).and_then(|()| writer.flush()).is_ok();
        if !ok {
            self.broken.store(true, Ordering::SeqCst);
        }
        ok
    }
}

enum Line {
    Eof,
    Data,
    TooLong,
}

fn read_line(reader: &mut impl BufRead, buf: &mut Vec<u8>, max: usize) -> io::Result<Line> {
    buf.clear();
    let n = reader.by_ref().take(max as u64 + 1).read_until(b'\n', buf)?;
    if n == 0 {
        return Ok(Line::Eof);
    }
    if buf.len() > max && buf.last() != Some(&b'\n') {
        loop {
            let available = reader.fill_buf()?;
            if available.is_empty() {
                break;
            }
            match available.iter().position(|&b| b == b'\n') {
                Some(pos) => {
                    reader.consume(pos + 1);
                    break;
                }
                None => {
                    let len = available.len();
                    reader.consume(len);
                }
            }
        }
        buf.clear();
        return Ok(Line::TooLong);
    }
    Ok(Line::Data)
}

type InFlight = Arc<Mutex<HashMap<Id, CancelFlag>>>;

struct Connection<W> {
    out: Arc<Outbox<W>>,
    caller: Caller,
    negotiated: Option<Protocol>,
    inflight: InFlight,
    workers: Vec<JoinHandle<()>>,
    legacy_forwarding: bool,
    stop: CancelFlag,
}

impl Server {
    pub fn serve_stream<R, W>(self: &Arc<Self>, reader: R, writer: W, caller: Caller) -> io::Result<()>
    where
        R: Read,
        W: Write + Send + 'static,
    {
        let mut reader = BufReader::with_capacity(64 * 1024, reader);
        let mut conn = Connection {
            out: Arc::new(Outbox::new(writer)),
            caller: Caller { transport: Transport::Stream, ..caller },
            negotiated: None,
            inflight: Arc::default(),
            workers: Vec::new(),
            legacy_forwarding: false,
            stop: CancelFlag::new(),
        };
        let mut line = Vec::with_capacity(4096);
        let result = loop {
            match read_line(&mut reader, &mut line, MAX_LINE_BYTES) {
                Ok(Line::Eof) => break Ok(()),
                Err(e) => break Err(e),
                Ok(Line::TooLong) => {
                    conn.out.send(&jsonrpc::failure(None, &Error::invalid_request("message exceeds the line limit")));
                    continue;
                }
                Ok(Line::Data) => {}
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match jsonrpc::parse(&line) {
                Err(failure) => {
                    conn.out.send(&failure.to_value());
                }
                Ok(Message::Response(_)) => {}
                Ok(Message::Notification(note)) => self.stream_notification(&mut conn, note),
                Ok(Message::Request(request)) => self.stream_request(&mut conn, request),
            }
            conn.workers.retain(|w| !w.is_finished());
        };
        for flag in lock(&conn.inflight).values() {
            flag.cancel();
        }
        conn.stop.cancel();
        for worker in conn.workers.drain(..) {
            let _ = worker.join();
        }
        result
    }

    fn stream_notification<W: Write + Send + 'static>(self: &Arc<Self>, conn: &mut Connection<W>, note: Notification) {
        match note.method.as_str() {
            "notifications/cancelled" => {
                if let Some(id) = note.params.get("requestId").and_then(Id::from_value)
                    && let Some(flag) = lock(&conn.inflight).get(&id)
                {
                    flag.cancel();
                }
            }
            "notifications/initialized" if conn.negotiated.is_some() && !conn.legacy_forwarding => {
                conn.legacy_forwarding = true;
                self.start_legacy_forwarder(conn);
            }
            _ => {}
        }
    }

    fn start_legacy_forwarder<W: Write + Send + 'static>(self: &Arc<Self>, conn: &mut Connection<W>) {
        let stop = conn.stop.clone();
        let server = Arc::clone(self);
        let out = Arc::clone(&conn.out);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let handle = thread::spawn(move || {
            let subscription = server.hub.subscribe();
            let _ = ready_tx.send(());
            let filter =
                Filter { tools: true, resources: server.has_resources(), prompts: server.has_prompts(), resource_uris: Vec::new() };
            loop {
                match subscription.receiver.recv_timeout(POLL) {
                    Ok(Change::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                    Ok(change) => {
                        if let Some((method, _)) = filter.notification_for(&change)
                            && !out.send(&hub::untagged_notification(method))
                        {
                            return;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }
                if stop.is_cancelled() {
                    return;
                }
            }
        });
        let _ = ready_rx.recv_timeout(Duration::from_secs(5));
        conn.workers.push(handle);
    }

    fn stream_request<W: Write + Send + 'static>(self: &Arc<Self>, conn: &mut Connection<W>, request: Request) {
        if request.method == "initialize" {
            let (result, protocol) = self.initialize(&request.params, Transport::Stream);
            conn.negotiated = Some(protocol);
            conn.out.send(&jsonrpc::success(&request.id, result));
            return;
        }
        let protocol = match era::resolve_stream(conn.negotiated.as_ref(), &request.method, &request.params) {
            Ok(p) => p,
            Err(_) if self.is_vendor(&request.method) => Protocol::legacy(LEGACY_VERSIONS[0]),
            Err(e) => {
                conn.out.send(&jsonrpc::failure(Some(&request.id), &e));
                return;
            }
        };
        let cancel = CancelFlag::new();
        let progress = match progress_token(&request.params) {
            Some(token) => {
                let out = Arc::clone(&conn.out);
                ProgressSink::new(Some(token), cancel.clone(), move |message| {
                    out.send(&message);
                })
            }
            None => ProgressSink::disabled(),
        };
        let context =
            CallContext { caller: conn.caller.clone(), protocol, request_id: request.id.clone(), cancel: cancel.clone(), progress };
        if !self.is_deferred(&request.method) {
            let outcome = self.dispatch(&request.method, &request.params, &context);
            deliver(&conn.out, &request.id, outcome);
            return;
        }
        {
            let mut inflight = lock(&conn.inflight);
            if inflight.contains_key(&request.id) {
                drop(inflight);
                conn.out.send(&jsonrpc::failure(Some(&request.id), &Error::invalid_request("request id is already in flight")));
                return;
            }
            if inflight.len() >= MAX_IN_FLIGHT {
                drop(inflight);
                conn.out.send(&jsonrpc::failure(Some(&request.id), &Error::internal("too many requests in flight")));
                return;
            }
            inflight.insert(request.id.clone(), cancel.clone());
        }
        let request_id = request.id.clone();
        let server = Arc::clone(self);
        let out = Arc::clone(&conn.out);
        let inflight = Arc::clone(&conn.inflight);
        let spawned = thread::Builder::new().name("mcp-request".into()).spawn(move || {
            let id = request.id.clone();
            let outcome = match server.dispatch(&request.method, &request.params, &context) {
                Outcome::Listen(filter) => {
                    server.stream_listen(&out, &context, filter);
                    Outcome::Cancelled
                }
                outcome => outcome,
            };
            lock(&inflight).remove(&id);
            if !cancel.is_cancelled() {
                deliver(&out, &id, outcome);
            }
        });
        match spawned {
            Ok(handle) => conn.workers.push(handle),
            Err(_) => {
                lock(&conn.inflight).remove(&request_id);
                conn.out.send(&jsonrpc::failure(Some(&request_id), &Error::internal("could not start a request worker")));
            }
        }
    }

    fn stream_listen<W: Write>(&self, out: &Outbox<W>, context: &CallContext, filter: Filter) {
        let id = &context.request_id;
        let subscription = self.hub.subscribe();
        if !out.send(&hub::acknowledgement(id, &filter)) {
            return;
        }
        loop {
            match subscription.receiver.recv_timeout(POLL) {
                Ok(Change::Shutdown) => {
                    if !context.is_cancelled() {
                        out.send(&jsonrpc::success(id, self.listen_closed(&context.protocol, id)));
                    }
                    return;
                }
                Ok(change) => {
                    if let Some((method, params)) = filter.notification_for(&change)
                        && !out.send(&hub::tagged_notification(id, method, params))
                    {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if context.is_cancelled() {
                return;
            }
        }
    }
}

fn deliver<W: Write>(out: &Outbox<W>, id: &Id, outcome: Outcome) {
    match outcome {
        Outcome::Reply(Ok(result)) => {
            out.send(&jsonrpc::success(id, result));
        }
        Outcome::Reply(Err(error)) => {
            out.send(&jsonrpc::failure(Some(id), &error));
        }
        Outcome::Listen(_) | Outcome::Cancelled => {}
    }
}
