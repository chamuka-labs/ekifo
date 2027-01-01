//! The small part of HTTP/1.1 this server speaks: one GET without a body per connection.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

use serde_json::json;

const MAX_HEAD_BYTES: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
/// For the whole request head, however slowly it arrives.
const READ_DEADLINE: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to take in the rest of a refused request, so that the client can read the answer.
const DRAIN_DEADLINE: Duration = Duration::from_millis(500);
const MAX_DRAIN_BYTES: usize = 256 * 1024;
const CHUNK_BYTES: usize = 4096;

/// The largest body ever sent.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// Sent with every response, refusals included. There is no CORS header on purpose.
const SECURITY_HEADERS: &str = "\
Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; \
require-trusted-types-for 'script'; trusted-types 'none'\r\n\
X-Content-Type-Options: nosniff\r\n\
X-Frame-Options: DENY\r\n\
Referrer-Policy: no-referrer\r\n\
Cross-Origin-Opener-Policy: same-origin\r\n\
Cross-Origin-Resource-Policy: same-origin\r\n\
Permissions-Policy: camera=(), geolocation=(), microphone=()\r\n\
Cache-Control: no-store\r\n\
Connection: close\r\n";

pub type Query = Vec<(String, String)>;

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Query,
    headers: Vec<(String, String)>,
}

impl Request {
    /// The value of a header. `name` is in lower case. A repeated header is refused, not guessed at.
    pub fn header(&self, name: &str) -> Result<Option<&str>, Refusal> {
        let mut values = self.headers.iter().filter(|(key, _)| key == name);
        let first = values.next().map(|(_, value)| value.as_str());
        if values.next().is_some() {
            return Err(Refusal::bad_request("a header is repeated"));
        }
        Ok(first)
    }
}

/// Why a request gets no answer. The message must not repeat request or world content.
#[derive(Debug)]
pub struct Refusal {
    status: u16,
    code: &'static str,
    message: String,
}

impl Refusal {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, "bad_request", message)
    }

    pub fn not_found() -> Self {
        Self::new(404, "not_found", "there is nothing here")
    }
}

pub struct Response {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

impl Response {
    pub fn ok(content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status: 200,
            content_type,
            body,
        }
    }

    pub fn refusal(refusal: &Refusal) -> Self {
        let error = json!({ "error": { "code": refusal.code, "message": refusal.message } });
        Self {
            status: refusal.status,
            content_type: "application/json",
            body: error.to_string().into_bytes(),
        }
    }

    pub fn send(self, stream: &mut TcpStream) -> io::Result<()> {
        stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
        let extra = match self.status {
            401 => "WWW-Authenticate: Bearer\r\n",
            405 => "Allow: GET\r\n",
            _ => "",
        };
        let head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{SECURITY_HEADERS}{extra}\r\n",
            self.status,
            reason(self.status),
            self.content_type,
            self.body.len(),
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(&self.body)?;
        stream.shutdown(Shutdown::Write)?;
        if self.status != 200 {
            drain(stream);
        }
        Ok(())
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Content Too Large",
        422 => "Unprocessable Content",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

// Closing with unread input resets the connection, which can destroy the answer on its way out.
fn drain(stream: &mut TcpStream) {
    let deadline = Instant::now() + DRAIN_DEADLINE;
    let mut chunk = [0; CHUNK_BYTES];
    let mut taken = 0;
    while taken < MAX_DRAIN_BYTES {
        match read_before(deadline, stream, &mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(read) => taken += read,
        }
    }
}

fn read_before(deadline: Instant, stream: &mut TcpStream, chunk: &mut [u8]) -> io::Result<usize> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(ErrorKind::TimedOut.into());
    }
    stream.set_read_timeout(Some(left))?;
    stream.read(chunk)
}

pub fn read_request(stream: &mut TcpStream) -> Result<Request, Refusal> {
    let deadline = Instant::now() + READ_DEADLINE;
    let mut head = Vec::new();
    let mut chunk = [0; CHUNK_BYTES];
    loop {
        let read = read_before(deadline, stream, &mut chunk)
            .map_err(|_| Refusal::new(408, "timeout", "the request did not arrive in time"))?;
        if read == 0 {
            return Err(Refusal::bad_request("the request is incomplete"));
        }
        head.extend_from_slice(&chunk[..read]);
        let is_too_large = head.len() > MAX_HEAD_BYTES;
        let scanned = &head[..head.len().min(MAX_HEAD_BYTES)];
        match parse(scanned)? {
            Some(request) => return Ok(request),
            None if is_too_large => {
                return Err(Refusal::new(
                    431,
                    "head_too_large",
                    "the request head is too large",
                ));
            }
            None => {}
        }
    }
}

/// `None` while the head is incomplete.
fn parse(head: &[u8]) -> Result<Option<Request>, Refusal> {
    let mut slots = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut parsed = httparse::Request::new(&mut slots);
    let status = parsed.parse(head).map_err(|error| match error {
        httparse::Error::TooManyHeaders => {
            Refusal::new(431, "head_too_large", "there are too many headers")
        }
        _ => Refusal::bad_request("the request is not valid HTTP/1.1"),
    })?;
    if status.is_partial() {
        return Ok(None);
    }
    let mut headers = Vec::with_capacity(parsed.headers.len());
    for header in parsed.headers.iter() {
        let value = std::str::from_utf8(header.value)
            .map_err(|_| Refusal::bad_request("a header is not UTF-8"))?;
        headers.push((header.name.to_ascii_lowercase(), value.to_owned()));
    }
    let target = parsed.path.unwrap_or_default();
    if !target.starts_with('/') {
        return Err(Refusal::bad_request("the target must be a path"));
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let request = Request {
        method: parsed.method.unwrap_or_default().to_owned(),
        path: path.to_owned(),
        query: parse_query(query)?,
        headers,
    };
    let length = request.header("content-length")?;
    if length.is_some_and(|length| length != "0") || request.header("transfer-encoding")?.is_some()
    {
        return Err(Refusal::new(
            413,
            "body_refused",
            "requests cannot have a body",
        ));
    }
    Ok(Some(request))
}

fn parse_query(query: &str) -> Result<Query, Refusal> {
    let pairs = query.split('&').filter(|pair| !pair.is_empty());
    pairs
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let decoded = decode(key).zip(decode(value));
            decoded.ok_or_else(|| Refusal::bad_request("the query is not valid"))
        })
        .collect()
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = text.bytes();
    let mut decoded = Vec::with_capacity(text.len());
    while let Some(byte) = bytes.next() {
        decoded.push(match byte {
            b'+' => b' ',
            b'%' => hex_digit(bytes.next()?)? << 4 | hex_digit(bytes.next()?)?,
            other => other,
        });
    }
    String::from_utf8(decoded).ok()
}

fn hex_digit(byte: u8) -> Option<u8> {
    let digit = char::from(byte).to_digit(16)?;
    u8::try_from(digit).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_are_decoded_strictly() {
        assert_eq!(decode("a%20b+c%C3%A9").as_deref(), Some("a b c\u{e9}"));
        for broken in ["%", "%2", "%zz", "%+1", "%ff"] {
            assert_eq!(decode(broken), None, "{broken}");
        }
    }
}
