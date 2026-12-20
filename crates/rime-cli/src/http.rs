//! A minimal HTTP/1.1 server for the faucet and the local dashboard: one request per connection,
//! bounded headers and bodies, and a cap on concurrent connections.
use crate::Res;
use crate::node::Permit;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::thread;
use std::time::Duration;

const MAX_HEAD: usize = 8 << 10;
const MAX_BODY: usize = 4 << 10;
const MAX_CONNS: usize = 32;

pub struct Request {
    pub method: String,
    pub path: String,
    /// Query and form fields, percent-decoded.
    pub fields: HashMap<String, String>,
    /// Lowercase header names.
    pub headers: HashMap<String, String>,
    /// Raw request body bytes.
    pub body: Vec<u8>,
    pub peer: IpAddr,
}

#[derive(Clone)]
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(status: u16, body: String) -> Response {
        Response { status, content_type: "application/json", body: body.into_bytes() }
    }

    pub fn html(body: &str) -> Response {
        Response { status: 200, content_type: "text/html; charset=utf-8", body: body.as_bytes().to_vec() }
    }

    pub fn error(status: u16, msg: &str) -> Response {
        Response::json(status, format!("{{\"error\":\"{}\"}}", escape(msg)))
    }
}

/// Escapes a string for a JSON string literal.
pub fn escape(s: &str) -> String {
    s.chars().flat_map(|c| match c {
        '"' => vec!['\\', '"'],
        '\\' => vec!['\\', '\\'],
        c if (c as u32) < 0x20 => format!("\\u{:04x}", c as u32).chars().collect(),
        c => vec![c],
    }).collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .map(|h| u8::from_str_radix(std::str::from_utf8(h).expect("ASCII"), 16).expect("hex digits"));
        match (b[i], hex) {
            (b'+', _) => out.push(b' '),
            (b'%', Some(v)) => {
                out.push(v);
                i += 2;
            }
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn fields(s: &str, into: &mut HashMap<String, String>) {
    for pair in s.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        into.insert(decode(k), decode(v));
    }
}

fn read(stream: &TcpStream, max_body: usize) -> Option<Request> {
    let peer = stream.peer_addr().ok()?.ip();
    let mut r = BufReader::new(stream.take((MAX_HEAD + max_body) as u64));
    let (mut line, mut head) = (String::new(), vec![]);
    loop {
        line.clear();
        r.read_line(&mut line).ok().filter(|&n| n > 0)?;
        if line == "\r\n" || line == "\n" {
            break;
        }
        head.push(line.trim_end().to_string());
        if head.iter().map(String::len).sum::<usize>() > MAX_HEAD {
            return None;
        }
    }
    let mut first = head.first()?.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?);
    let headers: HashMap<String, String> = head[1..].iter()
        .filter_map(|h| h.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut f = HashMap::new();
    fields(query, &mut f);
    let len: usize = headers.get("content-length").map_or(Some(0), |v| v.parse().ok())?;
    if len > max_body {
        return None;
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    if headers.get("content-type").is_some_and(|t| t.starts_with("application/x-www-form-urlencoded")) {
        fields(&String::from_utf8_lossy(&body), &mut f);
    }
    Some(Request { method, path: path.to_string(), fields: f, headers, body, peer })
}

fn write(mut s: &TcpStream, r: Response) {
    let reason = match r.status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; form-action 'self'\r\n\r\n",
        r.status, r.content_type, r.body.len()
    );
    let _ = s.write_all(head.as_bytes()).and_then(|_| s.write_all(&r.body));
}

/// Serves requests until the listener fails. Each connection carries one request.
pub fn serve(listen: SocketAddr, handler: impl Fn(&Request) -> Response + Send + Sync + 'static) -> Res {
    serve_with_limit(listen, MAX_BODY, handler)
}

/// Serves requests with a custom maximum request body size in bytes.
pub fn serve_with_limit(
    listen: SocketAddr,
    max_body: usize,
    handler: impl Fn(&Request) -> Response + Send + Sync + 'static,
) -> Res {
    let l = TcpListener::bind(listen).map_err(|e| format!("failed to listen on {listen}: {e}"))?;
    serve_listener_with_limit(l, max_body, handler)
}

/// Serves requests on an already-bound listener.
pub fn serve_listener(l: TcpListener, handler: impl Fn(&Request) -> Response + Send + Sync + 'static) -> Res {
    serve_listener_with_limit(l, MAX_BODY, handler)
}

fn serve_listener_with_limit(
    l: TcpListener,
    max_body: usize,
    handler: impl Fn(&Request) -> Response + Send + Sync + 'static,
) -> Res {
    let (handler, pool) = (Arc::new(handler), Arc::new(AtomicUsize::new(0)));
    for s in l.incoming().flatten() {
        let Some(permit) = Permit::take(&pool, MAX_CONNS) else { continue };
        let h = handler.clone();
        thread::spawn(move || {
            let _permit = permit;
            let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(60)));
            let r = match read(&s, max_body) {
                Some(req) => h(&req),
                None => Response::error(400, "bad request"),
            };
            write(&s, r);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_fields() {
        let mut f = HashMap::new();
        fields("address=drime1q%2Bx&amount=1+2&bad=%zz&tail=%4", &mut f);
        assert_eq!(f["address"], "drime1q+x");
        assert_eq!(f["amount"], "1 2");
        assert_eq!(f["bad"], "%zz");
        assert_eq!(f["tail"], "%4");
        assert_eq!(escape("a\"b\\\n"), "a\\\"b\\\\\\u000a");
    }
}
