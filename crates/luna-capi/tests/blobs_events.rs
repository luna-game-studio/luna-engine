use std::ffi::c_char;
use std::ptr;

use luna_capi::*;
use serde_json::{Value, json};

struct App(*mut LunaApp);

impl App {
    fn new() -> Self {
        let mut app = ptr::null_mut();
        assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
        App(app)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe { luna_app_destroy(self.0) };
    }
}

fn c(s: &str) -> *const c_char {
    s.as_ptr().cast()
}

fn take(mut buf: LunaBuf) -> Vec<u8> {
    let v = unsafe { std::slice::from_raw_parts(buf.ptr, buf.len) }.to_vec();
    unsafe { luna_buf_free(&mut buf) };
    v
}

fn spawn_empty(app: &App) -> u64 {
    let mut e = 0;
    let s = unsafe { luna_entity_spawn(app.0, ptr::null(), 0, ptr::null(), 0, &mut e) };
    assert_eq!(s, LUNA_OK);
    e
}

fn blob(app: &App, e: u64, id: u32) -> Result<Vec<u8>, LunaStatus> {
    let (mut p, mut len) = (ptr::null(), 0);
    match unsafe { luna_blob_get(app.0, e, id, &mut p, &mut len) } {
        LUNA_OK => Ok(unsafe { std::slice::from_raw_parts(p, len) }.to_vec()),
        s => Err(s),
    }
}

#[test]
fn a_blob_is_registered_set_read_and_freed_with_its_entity() {
    let app = App::new();
    let (mut id, mut again) = (u32::MAX, u32::MAX);
    let name = "c::text";
    assert_eq!(
        unsafe { luna_blob_register(app.0, c(name), name.len(), &mut id) },
        LUNA_OK
    );
    assert_eq!(
        unsafe { luna_blob_register(app.0, c(name), name.len(), &mut again) },
        LUNA_OK
    );
    assert_eq!(id, again);
    let e = spawn_empty(&app);
    assert_eq!(blob(&app, e, id), Err(LUNA_ERR_NOT_FOUND));
    let text = b"hello";
    assert_eq!(
        unsafe { luna_blob_set(app.0, e, id, text.as_ptr(), text.len()) },
        LUNA_OK
    );
    assert_eq!(blob(&app, e, id), Ok(text.to_vec()));
    assert_eq!(
        unsafe { luna_blob_set(app.0, e, id + 1, text.as_ptr(), 1) },
        LUNA_ERR_NOT_FOUND
    );

    assert_eq!(unsafe { luna_entity_despawn(app.0, e) }, LUNA_OK);
    assert_eq!(blob(&app, e, id), Err(LUNA_ERR_NOT_FOUND));
    assert_eq!(
        unsafe { luna_blob_set(app.0, e, id, text.as_ptr(), 1) },
        LUNA_ERR_NOT_FOUND
    );
}

/// `(seq, record, payload)` of packed events.
fn unpack(bytes: &[u8]) -> Vec<(u64, Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let h: LunaEventHeader =
            unsafe { (bytes[at..].as_ptr() as *const LunaEventHeader).read_unaligned() };
        let r = at + size_of::<LunaEventHeader>();
        let p = r + h.record_len as usize;
        let end = p + h.payload_len as usize;
        out.push((h.seq, bytes[r..p].to_vec(), bytes[p..end].to_vec()));
        at = end.next_multiple_of(8);
    }
    out
}

#[test]
fn events_are_sent_and_read_back_after_a_cursor_with_their_payloads() {
    let app = App::new();
    let desc = json!({
        "record": {"name": "c::Hit", "size": 4, "align": 4, "fields": [{"name": "v", "offset": 0, "kind": "u32"}]},
        "capacity": 2, "payload_bytes": 64,
    })
    .to_string();
    let mut ch = u32::MAX;
    assert_eq!(
        unsafe { luna_events_register(app.0, c(&desc), desc.len(), &mut ch) },
        LUNA_OK
    );
    let (name, mut found) = ("c::Hit", u32::MAX);
    assert_eq!(
        unsafe { luna_events_channel(app.0, c(name), name.len(), &mut found) },
        LUNA_OK
    );
    assert_eq!(found, ch);
    let mut out = LunaBuf::default();
    assert_eq!(
        unsafe { luna_events_describe(app.0, ch, &mut out) },
        LUNA_OK
    );
    let described: Value = serde_json::from_slice(&take(out)).unwrap();
    assert_eq!(described["capacity"], json!(2));
    assert_eq!(described["record"]["name"], json!("c::Hit"));

    let send = |v: u32, payload: &[u8]| {
        let mut seq = u64::MAX;
        let r = v.to_ne_bytes();
        let s = unsafe {
            luna_events_send(
                app.0,
                ch,
                r.as_ptr(),
                4,
                payload.as_ptr(),
                payload.len(),
                &mut seq,
            )
        };
        (s, seq)
    };
    assert_eq!(send(10, b""), (LUNA_OK, 0));
    assert_eq!(send(11, b"eleven"), (LUNA_OK, 1));
    assert_eq!(send(12, b""), (LUNA_OK, 2));
    let mut seq = 0;
    let short = unsafe { luna_events_send(app.0, ch, [0u8].as_ptr(), 1, ptr::null(), 0, &mut seq) };
    assert_eq!(short, LUNA_ERR_INVALID);

    let mut cursor = 0u64;
    let (mut buf, mut count) = (LunaBuf::default(), usize::MAX);
    assert_eq!(
        unsafe { luna_events_read(app.0, ch, &mut cursor, &mut buf, &mut count) },
        LUNA_OK
    );
    assert_eq!((cursor, count), (3, 2));
    assert_eq!(
        unpack(&take(buf)),
        vec![
            (1, 11u32.to_ne_bytes().to_vec(), b"eleven".to_vec()),
            (2, 12u32.to_ne_bytes().to_vec(), vec![])
        ],
        "the first event was dropped; the first seq shows the gap"
    );
    let (mut buf, mut count) = (LunaBuf::default(), usize::MAX);
    assert_eq!(
        unsafe { luna_events_read(app.0, ch, &mut cursor, &mut buf, &mut count) },
        LUNA_OK
    );
    assert_eq!((cursor, count, take(buf)), (3, 0, vec![]));
    let mut buf = LunaBuf::default();
    assert_eq!(
        unsafe { luna_events_read(app.0, ch + 1, &mut cursor, &mut buf, &mut count) },
        LUNA_ERR_NOT_FOUND
    );
}
