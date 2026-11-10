use crate::{ComponentDesc, EcsError};

/// Index of a registered event channel in one Registry.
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

/// One event: its sequence number in the channel, the fixed step it was sent in and whether
/// that step was a rollback re-run, its record bytes and its payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event<'a> {
    pub seq: u64,
    pub step: u64,
    pub resimulating: bool,
    pub record: &'a [u8],
    pub payload: &'a [u8],
}

pub(crate) struct Channel {
    pub desc: ChannelDesc,
    /// Sequence number of the oldest kept event.
    first: u64,
    /// Sequence number of the oldest stored event; `base..first` are dropped and wait for
    /// compaction.
    base: u64,
    /// Records of events `base..`, back to back.
    records: Vec<u8>,
    /// Payload offset of each event `base..`, counted in bytes sent since the channel was made.
    starts: Vec<u64>,
    /// Fixed step and `resimulating` flag of each event `base..`.
    headers: Vec<(u64, bool)>,
    /// Payload bytes from offset `payload_base` on.
    payloads: Vec<u8>,
    payload_base: u64,
    /// Payload bytes sent since the channel was made.
    payload_end: u64,
}

impl Channel {
    pub fn new(desc: ChannelDesc) -> Self {
        Channel {
            desc,
            first: 0,
            base: 0,
            records: Vec::new(),
            starts: Vec::new(),
            headers: Vec::new(),
            payloads: Vec::new(),
            payload_base: 0,
            payload_end: 0,
        }
    }

    /// Sequence number of the oldest kept event.
    pub fn first(&self) -> u64 {
        self.first
    }

    /// Drops every event; the next one sent gets sequence number `seq`.
    pub fn reset(&mut self, seq: u64) {
        let desc = self.desc.clone();
        *self = Channel::new(desc);
        (self.first, self.base) = (seq, seq);
    }

    pub fn end(&self) -> u64 {
        self.base + self.starts.len() as u64
    }

    /// Payload offset of event `seq` (`seq` up to `end()`).
    fn start(&self, seq: u64) -> u64 {
        self.starts
            .get((seq - self.base) as usize)
            .copied()
            .unwrap_or(self.payload_end)
    }

    fn event(&self, seq: u64) -> Event<'_> {
        let size = self.desc.record.size as usize;
        let at = (seq - self.base) as usize * size;
        let (s, e) = (self.start(seq), self.start(seq + 1));
        let (step, resimulating) = self.headers[(seq - self.base) as usize];
        Event {
            seq,
            step,
            resimulating,
            record: &self.records[at..at + size],
            payload: &self.payloads
                [(s - self.payload_base) as usize..(e - self.payload_base) as usize],
        }
    }

    pub fn send(
        &mut self,
        record: &[u8],
        payload: &[u8],
        header: (u64, bool),
    ) -> Result<u64, EcsError> {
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
        self.records.extend_from_slice(record);
        self.starts.push(self.payload_end);
        self.headers.push(header);
        self.payloads.extend_from_slice(payload);
        self.payload_end += payload.len() as u64;
        let end = self.end();
        while end - self.first > self.desc.capacity as u64
            || self.payload_end - self.start(self.first) > self.desc.payload_bytes as u64
        {
            self.first += 1;
        }
        // Dropping the dead prefix once it outgrows the kept events keeps sends O(1) amortized.
        let dead = (self.first - self.base) as usize;
        if dead > (end - self.first) as usize {
            let start = self.start(self.first);
            self.records.drain(..dead * self.desc.record.size as usize);
            self.starts.drain(..dead);
            self.headers.drain(..dead);
            self.payloads.drain(..(start - self.payload_base) as usize);
            self.payload_base = start;
            self.base = self.first;
        }
        Ok(end - 1)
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
        let from = cursor.next.min(self.end());
        cursor.next = self.end();
        let (from, end) = (
            (from - self.base) as usize,
            (self.end() - self.base) as usize,
        );
        Ok((from..end).map(move |i| self.event(self.base + i as u64)))
    }
}
