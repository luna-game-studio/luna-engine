//! Web transport: the browser's WebSocket, whose callbacks push into a queue the App drains.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{MessageEvent, UrlSearchParams, WebSocket};

use crate::{DEFAULT_PORT, Event};

const MIN_BACKOFF_MS: i32 = 100;
const MAX_BACKOFF_MS: i32 = 5000;

type Inbox = Arc<Mutex<VecDeque<Event>>>;

/// The open socket and the callbacks it calls, dropped together when replaced.
struct Socket {
    conn: u64,
    ws: WebSocket,
    owner: Arc<AtomicBool>,
    _callbacks: [Closure<dyn FnMut(JsValue)>; 3],
}

thread_local! {
    // A WebSocket cannot leave the page's thread, so it lives here rather than in the Registry.
    static SOCKET: RefCell<Option<Socket>> = const { RefCell::new(None) };
}

pub(crate) fn default_port() -> u16 {
    web_sys::window()
        .and_then(|w| w.location().search().ok())
        .and_then(|q| UrlSearchParams::new_with_str(&q).ok())
        .and_then(|p| p.get("luna_mcp"))
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_PORT)
}

pub(crate) struct Transport {
    inbox: Inbox,
    /// Cleared on drop, which stops reconnecting.
    alive: Arc<AtomicBool>,
}

impl Transport {
    pub(crate) fn open(url: String) -> Transport {
        let inbox = Inbox::default();
        let alive = Arc::new(AtomicBool::new(true));
        connect(
            Rc::new(url),
            inbox.clone(),
            alive.clone(),
            1,
            MIN_BACKOFF_MS,
        );
        Transport { inbox, alive }
    }

    pub(crate) fn poll(&self) -> Vec<Event> {
        self.inbox.lock().unwrap().drain(..).collect()
    }

    /// Dropped unless connection `conn` is still open.
    pub(crate) fn send(&self, conn: u64, text: String) {
        SOCKET.with_borrow(|s| {
            if let Some(s) = s
                && s.conn == conn
                && Arc::ptr_eq(&s.owner, &self.alive)
            {
                let _ = s.ws.send_with_str(&text);
            }
        });
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
        let mine = SOCKET.with_borrow_mut(|s| s.take_if(|s| Arc::ptr_eq(&s.owner, &self.alive)));
        if let Some(s) = mine {
            s.ws.set_onopen(None);
            s.ws.set_onmessage(None);
            s.ws.set_onclose(None);
            let _ = s.ws.close();
        }
    }
}

fn connect(url: Rc<String>, inbox: Inbox, alive: Arc<AtomicBool>, conn: u64, backoff_ms: i32) {
    if !alive.load(Ordering::Relaxed) {
        return;
    }
    let Ok(ws) = WebSocket::new(&url) else {
        return;
    };
    let opened = Rc::new(Cell::new(false));
    let on_open = {
        let (inbox, opened) = (inbox.clone(), opened.clone());
        Closure::<dyn FnMut(JsValue)>::new(move |_| {
            opened.set(true);
            inbox.lock().unwrap().push_back(Event::Connected(conn));
        })
    };
    let on_message = {
        let inbox = inbox.clone();
        Closure::<dyn FnMut(JsValue)>::new(move |e: JsValue| {
            if let Some(text) = e.unchecked_into::<MessageEvent>().data().as_string() {
                inbox.lock().unwrap().push_back(Event::Message(conn, text));
            }
        })
    };
    let on_close = {
        let alive = alive.clone();
        Closure::<dyn FnMut(JsValue)>::new(move |_| {
            inbox.lock().unwrap().push_back(Event::Disconnected(conn));
            let (delay, next) = if opened.get() {
                (MIN_BACKOFF_MS, MIN_BACKOFF_MS)
            } else {
                (backoff_ms, (backoff_ms * 2).min(MAX_BACKOFF_MS))
            };
            let (url, inbox, alive) = (url.clone(), inbox.clone(), alive.clone());
            let retry = Closure::once_into_js(move || connect(url, inbox, alive, conn + 1, next));
            if let Some(w) = web_sys::window() {
                let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(
                    retry.unchecked_ref(),
                    delay,
                );
            }
        })
    };
    ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    SOCKET.set(Some(Socket {
        conn,
        ws,
        owner: alive,
        _callbacks: [on_open, on_message, on_close],
    }));
}
