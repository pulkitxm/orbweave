use std::io::{self, BufReader, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::guard::{Guard, GuardConfig, loopback_hosts};
use super::parse::{self, BodyFraming, HttpError, Limits};
use super::pool::{ElasticPool, PoolConfig};
use super::request::Request;
use super::response::{ChunkedWriter, Response, write_continue, write_response};
use super::sse::SseStream;
use crate::auth::AuthThrottle;
use crate::cancel::CancelFlag;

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
pub struct ShutdownSignal(Arc<AtomicBool>);

impl ShutdownSignal {
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    fn set(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub limits: Limits,
    pub pool: PoolConfig,
    pub idle_timeout: Duration,
    pub max_requests_per_connection: usize,
    pub bearer_token: Option<String>,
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
}

impl<'a> Exchange<'a> {
    fn new(stream: &'a mut TcpStream, keep_alive: bool, shutdown: &'a ShutdownSignal, peer: SocketAddr) -> Self {
        Self { stream, keep_alive, state: ExchangeState::Pending, shutdown, peer }
    }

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
        match write_response(self.stream, &response, keep_alive) {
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
        let _ = stream.set_read_timeout(None);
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
        let stream = self.stream.try_clone()?;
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

struct Shared {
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
        let listener = TcpListener::bind(addr)?;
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
        let shared = Arc::new(Shared { guard, handler: Box::new(handler), config, shutdown: ShutdownSignal::default() });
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
        self.shared.guard.set_token(token);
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
        if pool.try_execute(Box::new(move || serve_connection(stream, conn_shared))).is_err() {
            let busy = Response::text(503, "server busy").header("Retry-After", "1");
            let _ = write_response(&mut overflow, &busy, false);
            let _ = overflow.shutdown(Shutdown::Both);
        }
    }
}

fn status_response(status: u16, message: &str) -> Response {
    Response::error(status, "bad_request", message)
}

fn serve_connection(stream: TcpStream, shared: Arc<Shared>) {
    let config = &shared.config;
    let Ok(peer) = stream.peer_addr() else { return };
    let _ = stream.set_read_timeout(Some(config.idle_timeout));
    let Ok(mut writer) = stream.try_clone() else { return };
    let mut reader = BufReader::with_capacity(8 * 1024, stream);
    for _ in 0..config.max_requests_per_connection.max(1) {
        let mut request = match parse::read_head(&mut reader, &config.limits) {
            Ok(Some(r)) => r,
            Ok(None) | Err(HttpError::Io(_)) => break,
            Err(HttpError::Status(status, message)) => {
                let _ = write_response(&mut writer, &status_response(status, message), false);
                break;
            }
        };
        request.peer = Some(peer);
        if shared.shutdown.is_set() {
            let _ = write_response(&mut writer, &Response::error(503, "shutting_down", "the server is shutting down"), false);
            break;
        }
        if let Err(rejection) = shared.guard.check(&request, peer, Instant::now()) {
            let _ = write_response(&mut writer, &rejection, false);
            break;
        }
        let framing = match parse::request_framing(&request, &config.limits) {
            Ok(f) => f,
            Err(HttpError::Status(status, message)) => {
                let _ = write_response(&mut writer, &status_response(status, message), false);
                break;
            }
            Err(HttpError::Io(_)) => break,
        };
        let expects_continue = request.header("expect").is_some_and(|v| v.eq_ignore_ascii_case("100-continue"));
        if expects_continue && request.minor_version >= 1 && framing != BodyFraming::Empty && write_continue(&mut writer).is_err() {
            break;
        }
        match parse::read_body(&mut reader, framing, &config.limits) {
            Ok(body) => request.body = body,
            Err(HttpError::Status(status, message)) => {
                let _ = write_response(&mut writer, &status_response(status, message), false);
                break;
            }
            Err(HttpError::Io(_)) => break,
        }
        let keep_alive = request.keep_alive() && !shared.shutdown.is_set();
        let mut exchange = Exchange::new(&mut writer, keep_alive, &shared.shutdown, peer);
        let outcome = shared.handler.handle(request, &mut exchange);
        let state = exchange.state;
        let keep = exchange.keep_alive;
        match (outcome, state) {
            (_, ExchangeState::Detached) => return,
            (Err(_), ExchangeState::Pending) | (Ok(()), ExchangeState::Pending) => {
                let _ = write_response(&mut writer, &Response::error(500, "internal", "handler produced no response"), false);
                break;
            }
            (Ok(()), ExchangeState::Responded) if keep => continue,
            _ => break,
        }
    }
    linger_close(&writer, reader);
}

const LINGER_TIME: Duration = Duration::from_secs(2);
const LINGER_BYTES: usize = 4 * 1024 * 1024;

fn linger_close(writer: &TcpStream, mut reader: BufReader<TcpStream>) {
    if writer.shutdown(Shutdown::Write).is_err() {
        return;
    }
    let deadline = Instant::now() + LINGER_TIME;
    let mut drained = reader.buffer().len();
    let mut sink = [0u8; 16 * 1024];
    let stream = reader.get_mut();
    while drained < LINGER_BYTES {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            break;
        }
        match stream.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained += n,
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}
