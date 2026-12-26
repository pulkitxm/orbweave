use std::io::{self, BufRead, BufReader, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::connections::{Connections, Slot};
use super::guard::{Guard, GuardConfig, loopback_hosts};
use super::parse::{self, BodyFraming, HttpError, Limits};
use super::pool::{ElasticPool, Job, PoolConfig};
use super::request::Request;
use super::response::{ChunkedWriter, Response, write_continue, write_for, write_response};
use super::sse::SseStream;
use crate::auth::{AuthThrottle, Token};
use crate::cancel::{CancelFlag, CancelHook};
use crate::timed::{TimedStream, is_timeout};

pub trait Handler: Send + Sync + 'static {
    fn handle(&self, request: Request, exchange: &mut Exchange<'_>) -> io::Result<()>;
}

impl<F> Handler for F
where
    F: Fn(Request, &mut Exchange<'_>) -> io::Result<()> + Send + Sync + 'static,
{
    fn handle(&self, request: Request, exchange: &mut Exchange<'_>) -> io::Result<()> {
        self(request, exchange)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ShutdownSignal(CancelFlag);

impl ShutdownSignal {
    pub fn is_set(&self) -> bool {
        self.0.is_cancelled()
    }

    pub fn on_set(&self, job: impl FnOnce() + Send + 'static) -> CancelHook {
        self.0.on_cancel(job)
    }

    fn set(&self) {
        self.0.cancel();
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub limits: Limits,
    pub pool: PoolConfig,
    pub idle_timeout: Duration,
    pub head_timeout: Duration,
    pub write_timeout: Duration,
    pub max_requests_per_connection: usize,
    pub bearer_token: Option<Token>,
    pub public_paths: Vec<String>,
    pub extra_allowed_hosts: Vec<String>,
    pub allowed_origins: Vec<String>,
    pub jsonrpc_paths: Vec<String>,
    pub realm: String,
    pub max_auth_failures: u32,
    pub auth_failure_window: Duration,
    pub auth_lockout: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            pool: PoolConfig::default(),
            idle_timeout: Duration::from_secs(30),
            head_timeout: Duration::from_secs(10),
            write_timeout: Duration::from_secs(30),
            max_requests_per_connection: 1000,
            bearer_token: None,
            public_paths: vec!["/healthz".into()],
            extra_allowed_hosts: Vec::new(),
            allowed_origins: Vec::new(),
            jsonrpc_paths: vec!["/mcp".into()],
            realm: "orbweave".into(),
            max_auth_failures: 10,
            auth_failure_window: Duration::from_secs(60),
            auth_lockout: Duration::from_secs(300),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExchangeState {
    Pending,
    Responded,
    Detached,
    Aborted,
}

pub struct Exchange<'a> {
    stream: &'a mut TcpStream,
    keep_alive: bool,
    state: ExchangeState,
    shutdown: &'a ShutdownSignal,
    peer: SocketAddr,
    method: String,
    control: &'a Arc<TcpStream>,
    shared: &'a Shared,
    generation: u64,
    live: Option<Slot<'a>>,
}

impl Exchange<'_> {
    pub fn peer(&self) -> SocketAddr {
        self.peer
    }

    pub fn is_responded(&self) -> bool {
        self.state != ExchangeState::Pending
    }

    pub fn shutdown_signal(&self) -> ShutdownSignal {
        self.shutdown.clone()
    }

    pub fn close_after_response(&mut self) {
        self.keep_alive = false;
    }

    pub fn respond(&mut self, response: Response) -> io::Result<()> {
        if self.state != ExchangeState::Pending {
            return Err(io::Error::other("response already sent"));
        }
        let keep_alive = self.keep_alive && !self.shutdown.is_set();
        match write_for(self.stream, &self.method, &response, keep_alive) {
            Ok(()) => {
                self.keep_alive = keep_alive;
                self.state = ExchangeState::Responded;
                Ok(())
            }
            Err(e) => {
                self.state = ExchangeState::Aborted;
                Err(e)
            }
        }
    }

    pub fn abort(&mut self) {
        self.state = ExchangeState::Aborted;
    }

    pub fn detach(&mut self) -> io::Result<TcpStream> {
        if self.state != ExchangeState::Pending {
            return Err(io::Error::other("response already sent"));
        }
        let stream = self.stream.try_clone()?;
        self.live = Some(self.shared.live.enter(self.control));
        if self.generation != self.shared.generation.load(Ordering::SeqCst) {
            self.state = ExchangeState::Aborted;
            return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "the token changed"));
        }
        self.state = ExchangeState::Detached;
        Ok(stream)
    }

    pub fn chunked(&mut self, status: u16, headers: &[(&str, &str)]) -> io::Result<ChunkedWriter<TcpStream>> {
        let stream = self.detach()?;
        ChunkedWriter::start(stream, status, headers)
    }

    pub fn sse(&mut self, extra_headers: &[(&str, &str)]) -> io::Result<SseStream<TcpStream>> {
        let stream = self.detach()?;
        SseStream::start(stream, extra_headers)
    }

    pub fn watch_disconnect(&self, cancel: &CancelFlag) -> io::Result<DisconnectWatch> {
        self.watch(cancel, Some(WATCH_POLL))
    }

    pub fn watch_until_closed(&self, cancel: &CancelFlag) -> io::Result<DisconnectWatch> {
        self.watch(cancel, None)
    }

    fn watch(&self, cancel: &CancelFlag, poll: Option<Duration>) -> io::Result<DisconnectWatch> {
        let stream = self.stream.try_clone()?;
        stream.set_read_timeout(poll)?;
        let done = Arc::new(AtomicBool::new(false));
        let watch_done = Arc::clone(&done);
        let cancel = cancel.clone();
        thread::Builder::new().name("http-disconnect-watch".into()).stack_size(64 * 1024).spawn(move || {
            let mut probe = [0u8; 1];
            while !watch_done.load(Ordering::SeqCst) {
                match stream.peek(&mut probe) {
                    Ok(0) => {
                        if !watch_done.load(Ordering::SeqCst) {
                            cancel.cancel();
                        }
                        return;
                    }
                    Ok(_) => return,
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {}
                    Err(_) => {
                        if !watch_done.load(Ordering::SeqCst) {
                            cancel.cancel();
                        }
                        return;
                    }
                }
            }
        })?;
        Ok(DisconnectWatch { done })
    }
}

pub struct DisconnectWatch {
    done: Arc<AtomicBool>,
}

impl Drop for DisconnectWatch {
    fn drop(&mut self) {
        self.done.store(true, Ordering::SeqCst);
    }
}

const WATCH_POLL: Duration = Duration::from_secs(1);
const ROOM_WAIT: Duration = Duration::from_millis(250);
const ROOM_POLL: Duration = Duration::from_micros(50);
const DRAIN_TIME: Duration = Duration::from_millis(500);

struct Shared {
    waiting: Connections,
    live: Connections,
    generation: AtomicU64,
    guard: Guard,
    handler: Box<dyn Handler>,
    config: ServerConfig,
    shutdown: ShutdownSignal,
}

pub struct Server {
    local_addr: SocketAddr,
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

impl Server {
    pub fn bind(addr: impl ToSocketAddrs, config: ServerConfig, handler: impl Handler) -> io::Result<Server> {
        Server::serve(TcpListener::bind(addr)?, config, handler)
    }

    pub fn serve(listener: TcpListener, config: ServerConfig, handler: impl Handler) -> io::Result<Server> {
        let local_addr = listener.local_addr()?;
        let mut allowed_hosts = loopback_hosts(local_addr.port());
        allowed_hosts.push(local_addr.to_string());
        allowed_hosts.extend(config.extra_allowed_hosts.iter().cloned());
        let guard_config = GuardConfig {
            allowed_hosts,
            allowed_origins: config.allowed_origins.clone(),
            public_paths: config.public_paths.clone(),
            jsonrpc_paths: config.jsonrpc_paths.clone(),
            realm: config.realm.clone(),
        };
        let throttle = AuthThrottle::new(config.max_auth_failures, config.auth_failure_window, config.auth_lockout);
        let guard = Guard::new(guard_config, config.bearer_token.clone(), throttle);
        let shared = Arc::new(Shared {
            waiting: Connections::default(),
            live: Connections::default(),
            generation: AtomicU64::new(0),
            guard,
            handler: Box::new(handler),
            config,
            shutdown: ShutdownSignal::default(),
        });
        let accept_shared = Arc::clone(&shared);
        let accept = thread::Builder::new().name("http-accept".into()).spawn(move || accept_loop(listener, accept_shared))?;
        Ok(Server { local_addr, shared, accept: Some(accept) })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.local_addr)
    }

    pub fn set_token(&self, token: Option<String>) {
        if self.shared.guard.set_token(token.map(Token::from)) {
            self.shared.generation.fetch_add(1, Ordering::SeqCst);
            self.shared.live.close_all();
        }
    }

    pub fn shutdown_signal(&self) -> ShutdownSignal {
        self.shared.shutdown.clone()
    }

    pub fn shutdown(&mut self) {
        self.shared.shutdown.set();
        if let Some(handle) = self.accept.take() {
            let wake = match self.local_addr.ip() {
                IpAddr::V4(ip) if ip.is_unspecified() => SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), self.local_addr.port()),
                IpAddr::V6(ip) if ip.is_unspecified() => SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), self.local_addr.port()),
                _ => self.local_addr,
            };
            let _ = TcpStream::connect_timeout(&wake, Duration::from_secs(1));
            let _ = handle.join();
            let shared = Arc::clone(&self.shared);
            let _ = thread::Builder::new().name("http-drain".into()).spawn(move || {
                thread::sleep(DRAIN_TIME);
                shared.live.close_all();
                shared.waiting.close_all();
            });
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    let pool = ElasticPool::new("http-worker", shared.config.pool);
    for stream in listener.incoming() {
        if shared.shutdown.is_set() {
            return;
        }
        let stream = match stream {
            Ok(s) => s,
            Err(_) => {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let Ok(mut overflow) = stream.try_clone() else { continue };
        let conn_shared = Arc::clone(&shared);
        if !run_or_make_room(&pool, &shared, Box::new(move || serve_connection(stream, conn_shared))) {
            let busy = Response::text(503, "server busy").header("Retry-After", "1");
            let _ = write_response(&mut overflow, &busy, false);
            let _ = overflow.shutdown(Shutdown::Both);
        }
    }
}

fn run_or_make_room(pool: &ElasticPool, shared: &Shared, job: Job) -> bool {
    let Err(mut job) = pool.try_execute(job) else { return true };
    let mut made_room = shared.waiting.close_oldest();
    let deadline = Instant::now() + ROOM_WAIT;
    while Instant::now() < deadline {
        match pool.try_execute(job) {
            Ok(()) => return true,
            Err(back) => job = back,
        }
        made_room = made_room || shared.waiting.close_oldest();
        thread::sleep(ROOM_POLL);
    }
    false
}

fn status_response(status: u16, message: &str) -> Response {
    Response::error(status, "bad_request", message)
}

fn read_request(reader: &mut BufReader<TimedStream>, config: &ServerConfig) -> Result<Option<Request>, HttpError> {
    reader.get_mut().set_deadline(Some(Instant::now() + config.idle_timeout));
    if reader.fill_buf()?.is_empty() {
        return Ok(None);
    }
    reader.get_mut().set_deadline(Some(Instant::now() + config.head_timeout));
    let request = match parse::read_head(reader, &config.limits) {
        Err(HttpError::Io(e)) if is_timeout(&e) => Err(HttpError::Status(408, "the request took too long")),
        other => other,
    };
    reader.get_mut().set_deadline(None);
    request
}

fn read_request_body(
    reader: &mut BufReader<TimedStream>,
    writer: &mut TcpStream,
    request: &Request,
    shared: &Shared,
) -> Result<Vec<u8>, HttpError> {
    let config = &shared.config;
    let framing = parse::request_framing(request, &config.limits)?;
    if framing == BodyFraming::Empty {
        return Ok(Vec::new());
    }
    if shared.guard.is_public(&request.path) {
        return Err(HttpError::Status(413, "this path does not take a body"));
    }
    let expects_continue = request.header("expect").is_some_and(|v| v.eq_ignore_ascii_case("100-continue"));
    if expects_continue && request.minor_version >= 1 {
        write_continue(writer)?;
    }
    reader.get_ref().get_ref().set_read_timeout(Some(config.idle_timeout))?;
    parse::read_body(reader, framing, &config.limits).map_err(|e| match e {
        HttpError::Io(e) if is_timeout(&e) => HttpError::Status(408, "the body took too long"),
        other => other,
    })
}

fn serve_connection(stream: TcpStream, shared: Arc<Shared>) {
    let config = &shared.config;
    let Ok(peer) = stream.peer_addr() else { return };
    let _ = stream.set_write_timeout(Some(config.write_timeout));
    let Ok(mut writer) = stream.try_clone() else { return };
    let Ok(control) = stream.try_clone().map(Arc::new) else { return };
    let mut reader = BufReader::with_capacity(8 * 1024, TimedStream::new(stream));
    let most = config.max_requests_per_connection.max(1);
    for served in 1..=most {
        let waiting = shared.waiting.enter(&control);
        let mut request = match read_request(&mut reader, config) {
            Ok(Some(r)) => r,
            Ok(None) | Err(HttpError::Io(_)) => break,
            Err(HttpError::Status(status, message)) => {
                let _ = write_response(&mut writer, &status_response(status, message), false);
                break;
            }
        };
        drop(waiting);
        request.peer = Some(peer);
        let method = request.method.clone();
        if shared.shutdown.is_set() {
            let _ = write_for(&mut writer, &method, &Response::error(503, "shutting_down", "the server is shutting down"), false);
            break;
        }
        let generation = shared.generation.load(Ordering::SeqCst);
        if let Err(rejection) = shared.guard.check(&request, peer, Instant::now()) {
            let _ = write_for(&mut writer, &method, &rejection, false);
            break;
        }
        match read_request_body(&mut reader, &mut writer, &request, &shared) {
            Ok(body) => request.body = body,
            Err(HttpError::Status(status, message)) => {
                let _ = write_for(&mut writer, &method, &status_response(status, message), false);
                break;
            }
            Err(HttpError::Io(_)) => break,
        }
        let keep_alive = request.keep_alive() && served < most && !shared.shutdown.is_set();
        let mut exchange = Exchange {
            stream: &mut writer,
            keep_alive,
            state: ExchangeState::Pending,
            shutdown: &shared.shutdown,
            peer,
            method,
            control: &control,
            shared: &shared,
            generation,
            live: None,
        };
        let outcome = shared.handler.handle(request, &mut exchange);
        let state = exchange.state;
        let keep = exchange.keep_alive;
        drop(exchange);
        match (outcome, state) {
            (_, ExchangeState::Detached) => return,
            (_, ExchangeState::Pending) => {
                let _ = write_response(&mut writer, &Response::error(500, "internal", "handler produced no response"), false);
                break;
            }
            (Ok(()), ExchangeState::Responded) if keep => continue,
            _ => break,
        }
    }
    let _lingering = shared.waiting.enter(&control);
    linger_close(&writer, reader);
}

const LINGER_TIME: Duration = Duration::from_secs(2);
const LINGER_BYTES: usize = 4 * 1024 * 1024;

fn linger_close(writer: &TcpStream, mut reader: BufReader<TimedStream>) {
    if writer.shutdown(Shutdown::Write).is_err() {
        return;
    }
    let deadline = Instant::now() + LINGER_TIME;
    let mut drained = reader.buffer().len();
    let mut sink = [0u8; 16 * 1024];
    let stream = reader.get_mut();
    stream.set_deadline(Some(deadline));
    while drained < LINGER_BYTES {
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained += n,
        }
    }
    let _ = stream.get_ref().shutdown(Shutdown::Both);
}
