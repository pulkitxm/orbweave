use std::net::{SocketAddr, ToSocketAddrs};
use std::time::Duration;

use orbweave_net::client::{ClientRequest, HttpClient};
use serde_json::Value;

use super::ConnectError;
use crate::error::{Outcome, outcome_from_value};
use crate::role::ClientOptions;
use crate::server::http::AGENT_HEADER;

pub const CALL_LIMIT: Duration = Duration::from_secs(620);

pub fn address(url: &str) -> Result<SocketAddr, ConnectError> {
    let Some(rest) = url.strip_prefix("http://") else {
        return Err(ConnectError::Failed(format!(
            "{url} is not an http:// URL; reach a remote orbweave through an SSH tunnel or a TLS-terminating proxy"
        )));
    };
    let host = rest.split('/').next().unwrap_or_default();
    let with_port = if host.contains(':') && !host.ends_with(']') { host.to_owned() } else { format!("{host}:80") };
    with_port
        .to_socket_addrs()
        .ok()
        .and_then(|mut addrs| addrs.next())
        .ok_or_else(|| ConnectError::Failed(format!("cannot resolve {host}")))
}

pub fn token(options: &ClientOptions) -> Result<String, ConnectError> {
    let Some(path) = &options.token_file else {
        return Err(ConnectError::Failed("--remote needs --token-file <path> or ORBWEAVE_TOKEN_FILE".into()));
    };
    std::fs::read_to_string(path)
        .map(|token| token.trim().to_owned())
        .map_err(|error| ConnectError::Failed(format!("cannot read the token file {path}: {error}")))
}

pub fn call(options: &ClientOptions, url: &str, id: &str, args: Value) -> Result<Outcome, ConnectError> {
    let addr = address(url)?;
    let token = token(options)?;
    let mut request = ClientRequest::post(&format!("/api/v1/commands/{id}")).bearer(&token).json(&args);
    if let Some(agent) = &options.agent {
        request = request.header(AGENT_HEADER, agent);
    }
    let client = HttpClient::connect_timeout(addr, Duration::from_secs(10))
        .map_err(|error| ConnectError::Failed(format!("cannot reach {url}: {error}")))?;
    let _ = client.set_read_timeout(Some(CALL_LIMIT));
    let mut client = client;
    let response = client.send(&request).map_err(|error| ConnectError::Failed(format!("the request to {url} failed: {error}")))?;
    client.close();
    match response.status {
        401 => Err(ConnectError::Failed("the remote browser rejected the token".into())),
        421 | 403 if response.json().ok().is_none_or(|body| body.get("error").is_none()) => {
            Err(ConnectError::Failed(format!("the remote browser refused the request ({})", response.status)))
        }
        status => {
            let body = response.json().map_err(|error| ConnectError::Failed(format!("the remote browser sent bad JSON: {error}")))?;
            if status == 200 { Ok(Ok(body)) } else { Ok(outcome_from_value(&body)) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_need_http_and_get_a_default_port() {
        assert_eq!(address("http://127.0.0.1:7777").ok(), Some("127.0.0.1:7777".parse().unwrap()));
        assert_eq!(address("http://127.0.0.1/api").ok(), Some("127.0.0.1:80".parse().unwrap()));
        assert!(address("https://box.example").is_err());
    }
}
