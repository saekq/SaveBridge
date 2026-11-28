//! A minimal HTTP/1.1 server side: one request per connection, bodies by
//! Content-Length, nothing else. Enough for a local UI; nothing listens
//! anywhere but 127.0.0.1.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;

pub const MAX_HEAD: usize = 64 * 1024;

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub content_length: usize,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    pub fn q(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads the request line and headers. The body stays in `reader`.
/// How long a client has to send its whole request head.
const HEAD_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

/// Reads one header line, never more than `room` bytes of it, and not past
/// `deadline`: a line with no end can neither fill memory nor hold a thread,
/// and a client trickling one byte at a time is cut off at the deadline
/// (each socket read waits at most until then).
fn read_line_capped(reader: &mut BufReader<TcpStream>, out: &mut String, room: usize, deadline: std::time::Instant) -> std::io::Result<usize> {
    use std::io::{Error, ErrorKind};
    let mut line: Vec<u8> = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Err(Error::new(ErrorKind::TimedOut, "request head took too long"));
        }
        let _ = reader.get_ref().set_read_timeout(Some(left));
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            break;
        }
        let (take, done) = match buf.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        if line.len() + take > room {
            return Err(Error::new(ErrorKind::InvalidData, "header too long"));
        }
        line.extend_from_slice(&buf[..take]);
        reader.consume(take);
        if done {
            break;
        }
    }
    let n = line.len();
    out.push_str(std::str::from_utf8(&line).map_err(|_| Error::new(ErrorKind::InvalidData, "header is not UTF-8"))?);
    Ok(n)
}

/// A connection that sends nothing for this long is closed.
const FIRST_BYTE: std::time::Duration = std::time::Duration::from_secs(3);

pub fn read_head(reader: &mut BufReader<TcpStream>) -> std::io::Result<Option<Request>> {
    let deadline = std::time::Instant::now() + HEAD_DEADLINE;
    let mut line = String::new();
    let mut total = 0usize;
    if read_line_capped(reader, &mut line, MAX_HEAD, deadline.min(std::time::Instant::now() + FIRST_BYTE))? == 0 {
        return Ok(None);
    }
    total += line.len();
    let mut parts = line.trim_end().splitn(3, ' ');
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        let n = read_line_capped(reader, &mut h, MAX_HEAD.saturating_sub(total), deadline)?;
        total += n;
        if n == 0 || total > MAX_HEAD {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "header too long"));
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let (path, qs) = target.split_once('?').unwrap_or((&target, ""));
    let query = qs
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect();
    let content_length = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    Ok(Some(Request { method, path: percent_decode(path), query, headers, content_length }))
}

pub fn read_body(reader: &mut BufReader<TcpStream>, len: usize, max: usize) -> std::io::Result<Vec<u8>> {
    if len > max {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "body too large"));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    Ok(body)
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    pub headers: Vec<(&'static str, String)>,
}

impl Response {
    pub fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response { status, content_type, body: body.into(), headers: Vec::new() }
    }
    pub fn json(status: u16, v: &savebridge_core::json::Value) -> Response {
        Response::new(status, "application/json; charset=utf-8", v.to_string_compact())
    }
    pub fn text(status: u16, s: &str) -> Response {
        Response::new(status, "text/plain; charset=utf-8", s.as_bytes().to_vec())
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        _ => "Status",
    }
}

pub fn write_response(stream: &mut TcpStream, r: &Response) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n",
        r.status,
        reason(r.status),
        r.content_type,
        r.body.len()
    );
    for (k, v) in &r.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&r.body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoding() {
        assert_eq!(percent_decode("a%20b+c%2Fd"), "a b c/d");
        assert_eq!(percent_decode("bad%zz%"), "bad%zz%");
        assert_eq!(percent_decode("%C3%A9"), "é");
    }
}
