//! Native transport: a background thread runs a blocking tungstenite client and talks to the App
//! thread over channels.

use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use tungstenite::{Message, WebSocket};

use crate::{DEFAULT_PORT, Event};

const MIN_BACKOFF: Duration = Duration::from_millis(100);
const MAX_BACKOFF: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a read waits before outgoing messages get their turn.
const POLL: Duration = Duration::from_millis(5);

pub(crate) fn default_port() -> u16 {
    DEFAULT_PORT
}

pub(crate) struct Transport {
    events: Mutex<Receiver<Event>>,
    /// Dropping it stops the thread.
    outbox: Sender<(u64, String)>,
}

impl Transport {
    pub(crate) fn open(url: String) -> Transport {
        let (event_tx, events) = mpsc::channel();
        let (outbox, outgoing) = mpsc::channel();
        std::thread::Builder::new()
            .name("luna-agent-link".into())
            .spawn(move || run(&url, &event_tx, &outgoing))
            .expect("cannot start the agent link thread");
        Transport {
            events: Mutex::new(events),
            outbox,
        }
    }

    pub(crate) fn poll(&self) -> Vec<Event> {
        self.events.lock().unwrap().try_iter().collect()
    }

    /// Dropped unless connection `conn` is still open.
    pub(crate) fn send(&self, conn: u64, text: String) {
        let _ = self.outbox.send((conn, text));
    }
}

fn run(url: &str, events: &Sender<Event>, outgoing: &Receiver<(u64, String)>) {
    let mut backoff = MIN_BACKOFF;
    for conn in 1.. {
        if let Some(mut ws) = connect(url) {
            backoff = MIN_BACKOFF;
            if events.send(Event::Connected(conn)).is_err() {
                return;
            }
            let stopped = serve(&mut ws, conn, events, outgoing);
            let _ = events.send(Event::Disconnected(conn));
            if stopped {
                return;
            }
        }
        // Whatever is sent while waiting belongs to a closed connection.
        let deadline = Instant::now() + backoff;
        loop {
            match outgoing.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

fn connect(url: &str) -> Option<WebSocket<TcpStream>> {
    let stream = TcpStream::connect(url.strip_prefix("ws://")?).ok()?;
    stream.set_nodelay(true).ok()?;
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT)).ok()?;
    let (ws, _) = tungstenite::client(url, stream).ok()?;
    ws.get_ref().set_read_timeout(Some(POLL)).ok()?;
    Some(ws)
}

/// Pumps one connection until it fails (`false`) or the transport is dropped (`true`).
fn serve(
    ws: &mut WebSocket<TcpStream>,
    conn: u64,
    events: &Sender<Event>,
    outgoing: &Receiver<(u64, String)>,
) -> bool {
    loop {
        loop {
            match outgoing.try_recv() {
                Ok((c, text)) if c == conn => {
                    if ws.send(Message::text(text)).is_err() {
                        return false;
                    }
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    return true;
                }
            }
        }
        match ws.read() {
            Ok(Message::Text(text)) => {
                if events
                    .send(Event::Message(conn, text.as_str().to_owned()))
                    .is_err()
                {
                    return true;
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return false,
        }
    }
}
