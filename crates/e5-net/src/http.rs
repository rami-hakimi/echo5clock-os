//! Just enough HTTP for the setup page. Small limits, no keep-alive, one request per connection.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 8 * 1024;
const MAX_BODY: usize = 2 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(5);

/// A request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// `GET`, `POST` or another method.
    pub method: String,
    /// Path without the query.
    pub path: String,
    /// `Host` header.
    pub host: String,
    /// `Origin` header, if sent.
    pub origin: Option<String>,
    /// Content.
    pub body: Vec<u8>,
}

/// Why a request was not read. Each has its HTTP status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    /// Not valid HTTP.
    Format,
    /// Longer than allowed.
    TooLong,
    /// Did not arrive in time, or the other side left.
    Gone,
}

/// Reads a request from `data`, or `None` if more is needed.
pub fn parse(data: &[u8]) -> Result<Option<Request>, Bad> {
    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if data.len() > MAX_HEAD { Err(Bad::TooLong) } else { Ok(None) };
    };
    if end > MAX_HEAD {
        return Err(Bad::TooLong);
    }
    let head = std::str::from_utf8(&data[..end]).map_err(|_| Bad::Format)?;
    let mut lines = head.split("\r\n");
    let first: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
    let [method, target, "HTTP/1.1" | "HTTP/1.0"] = first[..] else { return Err(Bad::Format) };
    if !target.starts_with('/') {
        return Err(Bad::Format);
    }
    let path = target.split('?').next().unwrap_or("").into();
    let mut request = Request { method: method.into(), path, ..Request::default() };
    let (mut length, mut hosts) = (None, 0);
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(Bad::Format)?;
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => {
                hosts += 1;
                request.host = value.into();
            }
            "origin" => request.origin = Some(value.into()),
            "content-length" => {
                let digits = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
                if length.is_some() || !digits {
                    return Err(Bad::Format);
                }
                length = Some(value.parse::<usize>().map_err(|_| Bad::TooLong)?);
            }
            // Chunked content is never needed here, and reading it wrongly would be a risk.
            "transfer-encoding" => return Err(Bad::Format),
            _ => {}
        }
    }
    let length = length.unwrap_or(0);
    if hosts != 1 {
        return Err(Bad::Format);
    }
    if length > MAX_BODY {
        return Err(Bad::TooLong);
    }
    let body = &data[end + 4..];
    if body.len() < length {
        return Ok(None);
    }
    request.body = body[..length].to_vec();
    Ok(Some(request))
}

/// Reads one request within the time limit, however slowly it arrives.
pub fn read(stream: &mut TcpStream) -> Result<Request, Bad> {
    let started = Instant::now();
    let (mut data, mut buffer) = (Vec::new(), [0; 1024]);
    loop {
        let left = TIME_LIMIT.checked_sub(started.elapsed()).filter(|t| !t.is_zero()).ok_or(Bad::Gone)?;
        stream.set_read_timeout(Some(left)).map_err(|_| Bad::Gone)?;
        match stream.read(&mut buffer) {
            Ok(0) => return Err(Bad::Gone),
            Ok(n) => data.extend_from_slice(&buffer[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(Bad::Gone),
        }
        if let Some(request) = parse(&data)? {
            return Ok(request);
        }
    }
}

/// Sends an HTML page and closes. The headers forbid scripts, framing, caching and foreign content.
pub fn reply(stream: &mut TcpStream, status: &str, html: &str) -> std::io::Result<()> {
    stream.set_write_timeout(Some(TIME_LIMIT))?;
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: same-origin\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; \
         frame-ancestors 'none'; base-uri 'none'\r\n\r\n",
        html.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(html.as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)
}

/// Value of a form field, or `None` if it is missing, repeated or badly written.
pub fn field(body: &[u8], name: &str) -> Option<String> {
    let body = std::str::from_utf8(body).ok()?;
    let mut values = body.split('&').filter_map(|p| p.split_once('=')).filter(|p| p.0 == name).map(|p| p.1);
    let value = values.next().filter(|_| values.next().is_none())?;
    let (mut out, mut bytes) = (Vec::new(), value.bytes());
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'+' => b' ',
            b'%' => {
                let digit = |b: Option<u8>| char::from(b?).to_digit(16);
                (digit(bytes.next())? << 4 | digit(bytes.next())?) as u8
            }
            _ => b,
        });
    }
    String::from_utf8(out).ok()
}

/// Makes text safe inside HTML and attribute values.
pub fn escape(text: &str) -> String {
    text.chars().fold(String::new(), |mut out, c| {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            '\'' => out += "&#39;",
            _ => out.push(c),
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &[u8] =
        b"POST /join?x=1 HTTP/1.1\r\nhost: clock\r\nContent-Length: 5\r\nOrigin: http://clock\r\n\r\nab=cd";

    #[test]
    fn a_request_in_pieces() {
        for n in 0..GOOD.len() {
            assert_eq!(parse(&GOOD[..n]), Ok(None), "{n}");
        }
        let r = parse(GOOD).unwrap().unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.host.as_str()), ("POST", "/join", "clock"));
        assert_eq!((r.origin.as_deref(), r.body.as_slice()), (Some("http://clock"), &b"ab=cd"[..]));
    }

    #[test]
    fn bad_requests() {
        let long = format!("GET / HTTP/1.1\r\nHost: a\r\nX: {}\r\n\r\n", "x".repeat(MAX_HEAD));
        for (data, why) in [
            ("GET /\r\n\r\n", Bad::Format),
            ("GET http://a/ HTTP/1.1\r\nHost: a\r\n\r\n", Bad::Format),
            ("GET / HTTP/1.1\r\n\r\n", Bad::Format),
            ("GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n", Bad::Format),
            ("GET / HTTP/1.1\r\nHost: a\r\nContent-Length: -1\r\n\r\n", Bad::Format),
            ("GET / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n", Bad::Format),
            ("GET / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n", Bad::Format),
            ("GET / HTTP/1.1\r\nHost: a\r\nContent-Length: 99999\r\n\r\n", Bad::TooLong),
            ("GET / HTTP/1.1\r\nHost: a\r\nContent-Length: 99999999999999999999999\r\n\r\n", Bad::TooLong),
            (&long, Bad::TooLong),
        ] {
            assert_eq!(parse(data.as_bytes()), Err(why), "{}", &data[..data.len().min(60)]);
        }
        assert_eq!(parse(&vec![b'a'; MAX_HEAD + 1]), Err(Bad::TooLong), "without waiting for the end");
    }

    #[test]
    fn form_fields() {
        let body = b"ssid=My+Caf%C3%A9&password=a%26b%3Dc%25&twice=1&twice=2&bad=%zz&cut=%4&bytes=%ff";
        assert_eq!(field(body, "ssid").as_deref(), Some("My Café"));
        assert_eq!(field(body, "password").as_deref(), Some("a&b=c%"));
        for name in ["twice", "bad", "cut", "bytes", "missing"] {
            assert_eq!(field(body, name), None, "{name}");
        }
        assert_eq!(escape("<a href=\"'&'\">"), "&lt;a href=&quot;&#39;&amp;&#39;&quot;&gt;");
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut seed = 3u64;
        for _ in 0..50_000 {
            let mut data = GOOD.to_vec();
            for _ in 0..4 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let at = (seed >> 33) as usize % data.len();
                data[at] = (seed >> 55) as u8;
            }
            if let Ok(Some(r)) = parse(&data) {
                let _ = field(&r.body, "ab");
            }
        }
    }
}
