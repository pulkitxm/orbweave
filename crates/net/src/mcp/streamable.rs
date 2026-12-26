use std::io;
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::era::{self, Era, HttpMeta, Protocol};
use super::hub::{self, Change, Filter};
use super::provider::{CallContext, Caller, ProgressSink, Transport};
use super::server::{Outcome, Server, progress_token};
use super::{HEADER_MISMATCH, LEGACY_VERSIONS, MISSING_REQUIRED_CLIENT_CAPABILITY, UNSUPPORTED_PROTOCOL_VERSION};
use crate::cancel::CancelFlag;
use crate::http::{DisconnectWatch, Exchange, Handler, Request, Response, SseStream};
use crate::jsonrpc::{self, Error, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, Message, PARSE_ERROR};

const KEEPALIVE: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(200);

enum CallEvent {
    Progress(Value),
    Done(Outcome),
}

pub(crate) fn http_status(error: &Error, era: Option<Era>) -> u16 {
    let code = error.code;
    if era == Some(Era::Legacy) {
        return if code == PARSE_ERROR || code == INVALID_REQUEST { 400 } else { 200 };
    }
    match code {
        METHOD_NOT_FOUND => 404,
        PARSE_ERROR
        | INVALID_REQUEST
        | INVALID_PARAMS
        | HEADER_MISMATCH
        | MISSING_REQUIRED_CLIENT_CAPABILITY
        | UNSUPPORTED_PROTOCOL_VERSION => 400,
        _ => 500,
    }
}

fn json_message(status: u16, message: &Value) -> Response {
    Response::json(status, message)
}

struct ClosingStream {
    watch: Option<DisconnectWatch>,
    stream: TcpStream,
}

impl Drop for ClosingStream {
    fn drop(&mut self) {
        self.watch.take();
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

fn open_event_stream(exchange: &mut Exchange<'_>, cancel: &CancelFlag) -> io::Result<(SseStream<TcpStream>, ClosingStream)> {
    let watch = exchange.watch_disconnect(cancel)?;
    let stream = exchange.detach()?;
    let closing = ClosingStream { watch: Some(watch), stream: stream.try_clone()? };
    Ok((SseStream::start(stream, &[])?, closing))
}

impl Server {
    pub fn http_handler(self: &Arc<Self>) -> impl Handler + use<> {
        let server = Arc::clone(self);
        move |request: Request, exchange: &mut Exchange<'_>| server.handle_http(request, exchange, None)
    }

    pub fn handle_http(self: &Arc<Self>, request: Request, exchange: &mut Exchange<'_>, caller: Option<Caller>) -> io::Result<()> {
        if request.method != "POST" {
            let error = jsonrpc::failure(None, &Error::invalid_request("the MCP endpoint accepts POST only"));
            return exchange.respond(json_message(405, &error).header("Allow", "POST"));
        }
        if let Some(content_type) = request.header("content-type")
            && !content_type.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json")
        {
            let error = jsonrpc::failure(None, &Error::invalid_request("Content-Type must be application/json"));
            return exchange.respond(json_message(415, &error));
        }
        let caller = caller.unwrap_or_else(|| Caller::http(Some(exchange.peer().to_string())));
        let caller = Caller { transport: Transport::Http, ..caller };
        let rpc = match jsonrpc::parse(&request.body) {
            Ok(Message::Request(rpc)) => rpc,
            Ok(Message::Notification(_)) => return exchange.respond(Response::new(202)),
            Ok(Message::Response(_)) => {
                let error = jsonrpc::failure(None, &Error::invalid_request("the server does not accept JSON-RPC responses"));
                return exchange.respond(json_message(400, &error));
            }
            Err(failure) => return exchange.respond(json_message(400, &failure.to_value())),
        };
        if rpc.method == "initialize" {
            let (result, _) = self.initialize(&rpc.params, Transport::Http);
            return exchange.respond(json_message(200, &jsonrpc::success(&rpc.id, result)));
        }
        let protocol = match era::resolve_http(request.header("mcp-protocol-version"), &rpc.params) {
            Ok(p) => p,
            Err(_) if self.is_vendor(&rpc.method) => Protocol::legacy(LEGACY_VERSIONS[0]),
            Err(e) => return exchange.respond(json_message(http_status(&e, None), &jsonrpc::failure(Some(&rpc.id), &e))),
        };
        let repeated = ["mcp-protocol-version", "mcp-method", "mcp-name"].into_iter().find(|name| request.headers.count(name) > 1);
        if let Some(name) = repeated {
            let error = super::header_mismatch(&format!("{name} was sent more than once"));
            return exchange.respond(json_message(400, &jsonrpc::failure(Some(&rpc.id), &error)));
        }
        let meta = HttpMeta {
            protocol_version: request.header("mcp-protocol-version"),
            method: request.header("mcp-method"),
            name: request.header("mcp-name"),
        };
        if let Err(e) = era::validate_http_headers(&meta, &rpc.method, &rpc.params, &protocol) {
            return exchange.respond(json_message(400, &jsonrpc::failure(Some(&rpc.id), &e)));
        }
        let era = protocol.era;
        let cancel = CancelFlag::new();
        let token = progress_token(&rpc.params);
        let wants_stream = token.is_some() && request.accepts_explicitly("text/event-stream");
        let (tx, rx) = mpsc::channel::<CallEvent>();
        let progress = match (&token, wants_stream) {
            (Some(token), true) => {
                let progress_tx = tx.clone();
                ProgressSink::new(Some(token.clone()), cancel.clone(), move |message| {
                    let _ = progress_tx.send(CallEvent::Progress(message));
                })
            }
            _ => ProgressSink::disabled(),
        };
        let context = CallContext { caller, protocol, request_id: rpc.id.clone(), cancel: cancel.clone(), progress };
        if !self.is_deferred(&rpc.method) || rpc.method == "subscriptions/listen" {
            return match self.dispatch(&rpc.method, &rpc.params, &context) {
                Outcome::Reply(Ok(result)) => exchange.respond(json_message(200, &jsonrpc::success(&rpc.id, result))),
                Outcome::Reply(Err(e)) => exchange.respond(json_message(http_status(&e, Some(era)), &jsonrpc::failure(Some(&rpc.id), &e))),
                Outcome::Listen(filter) => self.http_listen(exchange, &context, filter),
                Outcome::Cancelled => {
                    exchange.abort();
                    Ok(())
                }
            };
        }
        let server = Arc::clone(self);
        let worker_context = context.clone();
        let method = rpc.method.clone();
        let params = rpc.params.clone();
        thread::Builder::new().name("mcp-http-call".into()).spawn(move || {
            let outcome = server.dispatch(&method, &params, &worker_context);
            let _ = tx.send(CallEvent::Done(outcome));
        })?;
        if wants_stream { self.stream_call(exchange, &context, &rx) } else { self.json_call(exchange, &context, &rx) }
    }

    fn stream_call(&self, exchange: &mut Exchange<'_>, context: &CallContext, rx: &mpsc::Receiver<CallEvent>) -> io::Result<()> {
        let (mut sse, _closing) = match open_event_stream(exchange, &context.cancel) {
            Ok(opened) => opened,
            Err(e) => {
                context.cancel.cancel();
                return Err(e);
            }
        };
        let mut last_write = Instant::now();
        loop {
            let event = match rx.recv_timeout(POLL) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => {
                    if context.is_cancelled() {
                        return Ok(());
                    }
                    if last_write.elapsed() >= KEEPALIVE {
                        if sse.keepalive().is_err() {
                            context.cancel.cancel();
                            return Ok(());
                        }
                        last_write = Instant::now();
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            match event {
                CallEvent::Progress(message) => {
                    if sse.data(&message.to_string()).is_err() {
                        context.cancel.cancel();
                        return Ok(());
                    }
                    last_write = Instant::now();
                }
                CallEvent::Done(Outcome::Reply(result)) => {
                    if context.is_cancelled() {
                        return Ok(());
                    }
                    let message = match result {
                        Ok(value) => jsonrpc::success(&context.request_id, value),
                        Err(e) => jsonrpc::failure(Some(&context.request_id), &e),
                    };
                    sse.data(&message.to_string())?;
                    sse.finish()?;
                    return Ok(());
                }
                CallEvent::Done(_) => {
                    let _ = sse.finish();
                    return Ok(());
                }
            }
        }
    }

    fn json_call(&self, exchange: &mut Exchange<'_>, context: &CallContext, rx: &mpsc::Receiver<CallEvent>) -> io::Result<()> {
        let watch = exchange.watch_disconnect(&context.cancel)?;
        loop {
            match rx.recv_timeout(POLL) {
                Ok(CallEvent::Progress(_)) => {}
                Ok(CallEvent::Done(Outcome::Reply(result))) => {
                    drop(watch);
                    if context.is_cancelled() {
                        exchange.abort();
                        return Ok(());
                    }
                    let era = Some(context.protocol.era);
                    let response = match result {
                        Ok(value) => json_message(200, &jsonrpc::success(&context.request_id, value)),
                        Err(e) => json_message(http_status(&e, era), &jsonrpc::failure(Some(&context.request_id), &e)),
                    };
                    return exchange.respond(response);
                }
                Ok(CallEvent::Done(_)) | Err(RecvTimeoutError::Disconnected) => {
                    exchange.abort();
                    return Ok(());
                }
                Err(RecvTimeoutError::Timeout) => {
                    if context.is_cancelled() {
                        exchange.abort();
                        return Ok(());
                    }
                }
            }
        }
    }

    fn http_listen(&self, exchange: &mut Exchange<'_>, context: &CallContext, filter: Filter) -> io::Result<()> {
        let shutdown = exchange.shutdown_signal();
        let subscription = self.hub.subscribe();
        let (mut sse, _closing) = open_event_stream(exchange, &context.cancel)?;
        let id = &context.request_id;
        sse.data(&hub::acknowledgement(id, &filter).to_string())?;
        let mut last_write = Instant::now();
        loop {
            let closing = match subscription.receiver.recv_timeout(POLL) {
                Ok(Change::Shutdown) => true,
                Ok(change) => {
                    if let Some((method, params)) = filter.notification_for(&change) {
                        if sse.data(&hub::tagged_notification(id, method, params).to_string()).is_err() {
                            return Ok(());
                        }
                        last_write = Instant::now();
                    }
                    false
                }
                Err(RecvTimeoutError::Timeout) => shutdown.is_set(),
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            if context.is_cancelled() {
                return Ok(());
            }
            if closing {
                let closed = jsonrpc::success(id, self.listen_closed(&context.protocol, id));
                sse.data(&closed.to_string())?;
                sse.finish()?;
                return Ok(());
            }
            if last_write.elapsed() >= KEEPALIVE {
                if sse.keepalive().is_err() {
                    return Ok(());
                }
                last_write = Instant::now();
            }
        }
    }
}
