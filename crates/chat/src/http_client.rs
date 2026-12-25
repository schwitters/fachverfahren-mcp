//! A minimal HTTP client for JSON over plain HTTP in the local network.
//!
//! It speaks HTTP/1.0, so that responses are never chunked and end with the
//! connection.

use std::io;
use std::time::Duration;

use axum::http::Uri;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

const MAX_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
/// Small models on slow machines need their time.
const TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_PORT: u16 = 80;

/// Why a request failed.
#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    /// Only `http://host:port/path` is supported.
    #[error("{0} is not an http:// address")]
    Address(String),
    /// The connection failed.
    #[error("{address} cannot be reached: {source}")]
    Connection {
        /// The address.
        address: String,
        /// The cause.
        source: io::Error,
    },
    /// No complete answer arrived in time.
    #[error("{0} did not answer in time")]
    Timeout(String),
    /// The other side answered with an error.
    #[error("{address} answered {status}: {body}")]
    Status {
        /// The address.
        address: String,
        /// The status line.
        status: String,
        /// The answer.
        body: String,
    },
    /// The answer is not JSON over HTTP.
    #[error("{0} sent an answer that is not JSON")]
    Malformed(String),
}

/// Posts JSON and returns the JSON answer. `headers` are complete lines.
///
/// # Errors
///
/// Returns an [`HttpError`] unless a JSON answer with status 200 arrives.
pub async fn post_json(url: &str, headers: &[&str], body: &Value) -> Result<Value, HttpError> {
    let uri: Uri = url
        .parse()
        .map_err(|_| HttpError::Address(url.to_owned()))?;
    let host = match (uri.scheme_str(), uri.host()) {
        (Some("http"), Some(host)) => host,
        _ => return Err(HttpError::Address(url.to_owned())),
    };
    let port = uri.port_u16().unwrap_or(DEFAULT_PORT);
    let body = body.to_string();
    let mut request = format!(
        "POST {} HTTP/1.0\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        uri.path(),
        body.len()
    );
    for header in headers {
        request.push_str(header);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    request.push_str(&body);

    let response = timeout(TIMEOUT, exchange(host, port, request.as_bytes()))
        .await
        .map_err(|_| HttpError::Timeout(url.to_owned()))?
        .map_err(|source| HttpError::Connection {
            address: url.to_owned(),
            source,
        })?;
    let malformed = || HttpError::Malformed(url.to_owned());
    let response = String::from_utf8(response).map_err(|_| malformed())?;
    let (head, body) = response.split_once("\r\n\r\n").ok_or_else(malformed)?;
    let status = head.lines().next().unwrap_or_default();
    if status.split(' ').nth(1) != Some("200") {
        return Err(HttpError::Status {
            address: url.to_owned(),
            status: status.to_owned(),
            body: body.chars().take(500).collect(),
        });
    }
    serde_json::from_str(body).map_err(|_| malformed())
}

async fn exchange(host: &str, port: u16, request: &[u8]) -> io::Result<Vec<u8>> {
    let mut stream = TcpStream::connect((host, port)).await?;
    stream.write_all(request).await?;
    let mut response = Vec::new();
    stream
        .take(MAX_RESPONSE_BYTES)
        .read_to_end(&mut response)
        .await?;
    Ok(response)
}
