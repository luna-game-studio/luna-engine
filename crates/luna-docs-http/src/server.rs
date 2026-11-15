//! A small read-only HTTP/1.1 server on `127.0.0.1`: one listening thread, one short-lived
//! thread per connection, `Connection: close`. Requests whose `Host` or `Origin` is not a
//! loopback name are refused, so a page of another site cannot read the docs through DNS
//! rebinding. A page's path without a language is sent on to the one `Accept-Language` picks.

use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use crate::Call;
use crate::pages::{self, Response, Route};

/// The longest request head read.
const MAX_HEAD: usize = 16 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a request waits for the frame to run its call.
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);

/// Listens while it lives; dropping it stops the listening thread.
pub(crate) struct Server {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl Server {
    /// Listens on `127.0.0.1:<port>`; the receiver gets the calls of page requests.
    pub(crate) fn start(port: u16) -> io::Result<(Server, Receiver<Call>)> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let (calls, received) = mpsc::channel();
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("luna-docs-http".into())
            .spawn(move || listen(&listener, &stopped, &calls))?;
        Ok((Server { addr, stop }, received))
    }

    pub(crate) fn url(&self) -> String {
        format!("http://{}/", self.addr)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the blocking `accept` so the thread sees `stop` and drops the listener.
        let _ = TcpStream::connect(self.addr);
    }
}

fn listen(listener: &TcpListener, stop: &AtomicBool, calls: &Sender<Call>) {
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let (Ok(stream), calls) = (stream, calls.clone()) else {
            continue;
        };
        let _ = std::thread::Builder::new()
            .name("luna-docs-http-conn".into())
            .spawn(move || {
                let _ = handle(stream, &calls);
            });
    }
}

fn handle(mut stream: TcpStream, calls: &Sender<Call>) -> io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let response = match read_head(&mut stream)? {
        Some(head) => respond(&head, calls),
        None => pages::error(400, "Bad request"),
    };
    let Response {
        code,
        kind,
        body,
        headers,
    } = response;
    let reason = match code {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let mut head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    head.push_str(
        "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

/// The request head up to the blank line, or `None` when it is too long or not UTF-8.
fn read_head(stream: &mut TcpStream) -> io::Result<Option<String>> {
    let mut head = Vec::new();
    let mut buf = [0u8; 2048];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut buf)?;
        if n == 0 || head.len() + n > MAX_HEAD {
            return Ok(None);
        }
        head.extend_from_slice(&buf[..n]);
    }
    Ok(String::from_utf8(head).ok())
}

fn respond(head: &str, calls: &Sender<Call>) -> Response {
    let mut request = head.split("\r\n").next().unwrap_or("").split(' ');
    let (method, target) = (request.next().unwrap_or(""), request.next().unwrap_or(""));
    let header = |name: &str| {
        head.split("\r\n").skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
        })
    };
    if !header("host").is_some_and(loopback_host) {
        return pages::error(403, "Only loopback hosts are served");
    }
    if let Some(origin) = header("origin") {
        let host = origin
            .strip_prefix("http://")
            .or(origin.strip_prefix("https://"));
        if !host.is_some_and(loopback_host) {
            return pages::error(403, "Only loopback origins are served");
        }
    }
    if method != "GET" {
        return pages::error(405, "Read-only: only GET is served");
    }
    // The target goes back in a `Location` header.
    if target.contains(char::is_control) {
        return pages::error(400, "Bad request");
    }
    let Some((lang, route)) = pages::route(target) else {
        return pages::error(404, "No such page");
    };
    let lang = match (lang, &route) {
        (Some(lang), _) => lang,
        (None, Route::Api(..)) => "en",
        (None, _) => return pages::redirect(pages::pick(header("accept-language")), target),
    };
    let Some((id, args)) = pages::call(lang, &route) else {
        return pages::render(lang, &route, Ok(serde_json::Value::Null));
    };
    let (reply, result) = mpsc::channel();
    if calls.send(Call { id, args, reply }).is_err() {
        return pages::error(503, "The docs server is stopping");
    }
    match result.recv_timeout(FRAME_TIMEOUT) {
        Ok(result) => pages::render(lang, &route, result),
        Err(_) => pages::error(503, "The engine did not run a frame in time"),
    }
}

/// Whether `host` (`name[:port]`) names this machine: `127.0.0.1`, `localhost` or `[::1]`.
fn loopback_host(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').map_or(host, |(name, _)| name),
    };
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}
