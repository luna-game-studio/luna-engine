use std::collections::VecDeque;

use crate::{ComponentDesc, EcsError};

/// Index of a registered event channel in one World.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChannelId(pub u32);

/// An event channel: POD records laid out like a component, each with optional payload bytes.
/// The channel keeps the newest `capacity` events whose payloads total at most `payload_bytes`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelDesc {
    pub record: ComponentDesc,
    pub capacity: u32,
    pub payload_bytes: u32,
}

/// Where a reader stopped in a channel: the sequence number of the next event to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventCursor {
    pub channel: ChannelId,
    pub next: u64,
}

/// The channel dropped `lost` events the reader had not read; its cursor moved to the oldest
/// event still kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missed {
    pub lost: u64,
}

/// One event: its sequence number in the channel, its record bytes and its payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event<'a> {
    pub seq: u64,
    pub record: &'a [u8],
    pub payload: &'a [u8],
}

type Bytes = Box<[u8]>;

pub(crate) struct Channel {
    pub desc: ChannelDesc,
    /// Sequence number of `events[0]`.
    first: u64,
    /// Record and payload of each kept event.
    events: VecDeque<(Bytes, Bytes)>,
    payload_total: usize,
}

impl Channel {
    pub fn new(desc: ChannelDesc) -> Self {
        Channel {
            desc,
            first: 0,
            events: VecDeque::new(),
            payload_total: 0,
        }
    }

    pub fn end(&self) -> u64 {
        self.first + self.events.len() as u64
    }

    pub fn send(&mut self, record: Box<[u8]>, payload: Box<[u8]>) -> Result<u64, EcsError> {
        if record.len() != self.desc.record.size as usize {
            return Err(EcsError::SizeMismatch {
                name: self.desc.record.name.clone(),
                expected: self.desc.record.size,
                got: record.len() as u32,
            });
        }
        if payload.len() > self.desc.payload_bytes as usize {
            return Err(EcsError::PayloadTooLarge {
                channel: self.desc.record.name.clone(),
                limit: self.desc.payload_bytes,
                got: payload.len(),
            });
        }
        self.payload_total += payload.len();
        self.events.push_back((record, payload));
        while self.events.len() > self.desc.capacity as usize
            || self.payload_total > self.desc.payload_bytes as usize
        {
            let (_, old) = self.events.pop_front().unwrap();
            self.payload_total -= old.len();
            self.first += 1;
        }
        Ok(self.end() - 1)
    }

    pub fn read<'a>(
        &'a self,
        cursor: &mut EventCursor,
    ) -> Result<impl ExactSizeIterator<Item = Event<'a>> + use<'a>, Missed> {
        if cursor.next < self.first {
            let lost = self.first - cursor.next;
            cursor.next = self.first;
            return Err(Missed { lost });
        }
        let from = (cursor.next - self.first).min(self.events.len() as u64);
        cursor.next = self.end();
        Ok(self
            .events
            .range(from as usize..)
            .enumerate()
            .map(move |(i, (record, payload))| Event {
                seq: self.first + from + i as u64,
                record,
                payload,
            }))
    }
}
