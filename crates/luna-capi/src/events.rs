//! Event channels: bounded logs of POD records with optional payload bytes.

use std::ffi::c_char;

use luna_app::reflect;
use luna_ecs::{ChannelDesc, ChannelId, Event, EventCursor, Registry};

use crate::module::in_open_module;
use crate::*;

/// Precedes each event in the buffer `luna_events_read` fills: the record (`record_len` bytes)
/// and the payload (`payload_len` bytes) follow, then zeros up to the next multiple of 8 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LunaEventHeader {
    pub seq: u64,
    pub record_len: u32,
    pub payload_len: u32,
}

/// Precedes each event in the buffer `luna_events_read2` fills: `step` is the fixed step it was
/// sent in, `flags` bit 0 (`LUNA_EVENT_RESIMULATING`) marks an event sent while resimulating;
/// the record and payload follow, then zeros up to the next multiple of 8 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LunaEventHeader2 {
    pub seq: u64,
    pub step: u64,
    pub record_len: u32,
    pub payload_len: u32,
    pub flags: u32,
    pub reserved: u32,
}

/// `LunaEventHeader2::flags`: the event was sent while a past step was simulated again.
pub const LUNA_EVENT_RESIMULATING: u32 = 1;

pub(crate) fn channel(registry: &Registry, id: u32) -> Res<&ChannelDesc> {
    registry.channel_desc(ChannelId(id)).map_or_else(
        || {
            err(
                LUNA_ERR_NOT_FOUND,
                format!("event channel id {id} is not registered"),
            )
        },
        Ok,
    )
}

/// Registers an event channel from a JSON descriptor `{record: <component descriptor as in
/// luna_component_register>, capacity, payload_bytes}`: it keeps the newest `capacity` events
/// whose payloads total at most `payload_bytes`. The same record layout returns the existing id.
///
/// # Safety
/// `app` must be a live App; `json` must point to `len` bytes; `out_id` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_events_register(
    app: *mut LunaApp,
    json: *const c_char,
    len: usize,
    out_id: *mut u32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let desc = reflect::parse_channel(&json_arg(json, len, "json")?)
            .or_else(|e| err(LUNA_ERR_INVALID, e.0))?;
        let id = in_open_module(app, |w| w.register_channel(desc))?;
        put(out_id, id.0, "out_id")
    })
}

/// Looks a channel up by its record's name.
///
/// # Safety
/// `app` must be a live App; `name` must point to `len` bytes; `out_id` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_events_channel(
    app: *mut LunaApp,
    name: *const c_char,
    len: usize,
    out_id: *mut u32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let name = text(name, len, "name")?;
        match app.registry.channel_id(name) {
            Some(id) => put(out_id, id.0, "out_id"),
            None => err(
                LUNA_ERR_NOT_FOUND,
                format!("no event channel named `{name}`"),
            ),
        }
    })
}

/// Writes the channel's JSON descriptor (as `luna_events_register` takes it) to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_events_describe(
    app: *mut LunaApp,
    channel: u32,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let desc = self::channel(&self::app(app)?.registry, channel)?;
        put_json(out, &reflect::describe_channel(desc))
    })
}

/// Appends an event: `record_len` must be the record's size; the payload may be empty. Writes
/// its sequence number to `out_seq` unless it is null. The oldest events beyond the channel's
/// bounds are dropped.
///
/// # Safety
/// `app` must be a live App; `record` and `payload` must point to their lengths in bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_events_send(
    app: *mut LunaApp,
    channel: u32,
    record: *const u8,
    record_len: usize,
    payload: *const u8,
    payload_len: usize,
    out_seq: *mut u64,
) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        self::channel(registry, channel)?;
        let seq = registry.send_event(
            ChannelId(channel),
            bytes(record, record_len, "record")?,
            bytes(payload, payload_len, "payload")?,
        )?;
        if let Some(out) = unsafe { out_seq.as_mut() } {
            *out = seq;
        }
        Ok(())
    })
}

/// Reads the events from sequence number `*cursor` on into `out`, each a `LunaEventHeader`
/// followed by its record and payload, and their number into `out_count`; moves `*cursor` past
/// them. If the channel dropped events the cursor had not read, reading starts at the oldest
/// event kept: the first event's `seq` minus the old cursor is the number lost.
///
/// # Safety
/// `app` must be a live App; `cursor`, `out` and `out_count` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_events_read(
    app: *mut LunaApp,
    channel: u32,
    cursor: *mut u64,
    out: *mut LunaBuf,
    out_count: *mut usize,
) -> LunaStatus {
    guard(|| {
        let registry = &self::app(app)?.registry;
        read(registry, channel, cursor, out, out_count, |events| {
            luna_abi::pack_events(events.map(|e| (e.seq, e.record, e.payload)))
        })
    })
}

/// As `luna_events_read`, with a `LunaEventHeader2` before each event, which also carries the
/// fixed step it was sent in and whether it was sent while resimulating.
///
/// # Safety
/// `app` must be a live App; `cursor`, `out` and `out_count` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_events_read2(
    app: *mut LunaApp,
    channel: u32,
    cursor: *mut u64,
    out: *mut LunaBuf,
    out_count: *mut usize,
) -> LunaStatus {
    guard(|| read2(&self::app(app)?.registry, channel, cursor, out, out_count))
}

/// The body of `luna_events_read2` on `registry`.
pub(crate) fn read2(
    registry: &Registry,
    channel: u32,
    cursor: *mut u64,
    out: *mut LunaBuf,
    out_count: *mut usize,
) -> Res {
    read(registry, channel, cursor, out, out_count, |events| {
        let events = events.map(|e| (e.seq, e.step, e.resimulating, e.record, e.payload));
        luna_abi::pack_read_events(events)
    })
}

fn read<'w>(
    registry: &'w Registry,
    channel: u32,
    cursor: *mut u64,
    out: *mut LunaBuf,
    out_count: *mut usize,
    pack: impl FnOnce(&mut dyn ExactSizeIterator<Item = Event<'w>>) -> Vec<u8>,
) -> Res {
    self::channel(registry, channel)?;
    let since = non_null(cursor, "cursor")?;
    non_null(out_count, "out_count")?;
    let mut c = EventCursor {
        channel: ChannelId(channel),
        next: *since,
    };
    let mut events = match registry.read_events(&mut c) {
        Ok(events) => events,
        Err(_) => registry
            .read_events(&mut c)
            .expect("cursor is at the oldest event"),
    };
    let count = events.len();
    put_buf(out, pack(&mut events))?;
    *since = c.next;
    put(out_count, count, "out_count")
}
