//! Input the game handled before the UI (Godot: `set_input_as_handled` in `_input`).

use std::collections::HashSet;

use luna_ecs::{ChannelDesc, ChannelId, Component, EventCursor, Registry, component};

component! {
    /// A record of the `luna-ui::UiHandledInput` channel: the game handled the
    /// `luna-platform-module::InputEvent` record `seq` before the UI routes it, so the UI only
    /// keeps the hover and the held buttons up to date and leaves it out of `UnhandledInput`.
    /// Send it in `First`, after `luna.platform` sent the record and before `luna.ui.route`.
    #[derive(Default)]
    pub struct UiHandledInput { pub seq: u64 }
}

/// The channel of [`UiHandledInput`] records; any module sends to it.
pub fn handled_channel(registry: &mut Registry) -> ChannelId {
    registry
        .register_channel(ChannelDesc {
            record: UiHandledInput::descriptor(),
            capacity: 4096,
            payload_bytes: 0,
        })
        .expect("the UiHandledInput record is a valid descriptor")
}

/// Marks input record `seq` as handled by the game, so the UI does not route it.
pub fn set_input_as_handled(registry: &mut Registry, seq: u64) {
    let ch = handled_channel(registry);
    let sent = registry.send_event(ch, &seq.to_le_bytes(), &[]);
    sent.expect("UiHandledInput records fit their channel");
}

/// The records marked since `cursor`.
pub(crate) fn read(registry: &Registry, cursor: &mut EventCursor) -> HashSet<u64> {
    let read = match registry.read_events(cursor) {
        Ok(evs) => evs,
        Err(missed) => {
            log::warn!("ui routing missed {} handled-input marks", missed.lost);
            registry
                .read_events(cursor)
                .expect("the cursor was moved to the oldest event")
        }
    };
    read.map(|e| u64::from_le_bytes(e.record.try_into().expect("an 8-byte record")))
        .collect()
}
