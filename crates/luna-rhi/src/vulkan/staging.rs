//! Bookkeeping of the staging ring that host writes are copied through.

use std::collections::VecDeque;

/// Offsets handed out are multiples of this, which every texel size divides.
const ALIGN: u64 = 16;

/// Hands out ranges of a ring of `size` bytes. A range stays taken until the submission that reads
/// it completes; ranges handed out since the last submission belong to the next one.
pub(super) struct Ring {
    size: u64,
    /// Bytes handed out and given back since creation; offsets are these modulo `size`.
    head: u64,
    tail: u64,
    /// The timeline value of each submission and where its ranges end.
    in_flight: VecDeque<(u64, u64)>,
}

impl Ring {
    pub fn new(size: u64) -> Self {
        Ring {
            size,
            head: 0,
            tail: 0,
            in_flight: VecDeque::new(),
        }
    }

    /// The offset of `len` free bytes, or `None` when the ring has no such room.
    pub fn alloc(&mut self, len: u64) -> Option<u64> {
        let len = len.next_multiple_of(ALIGN);
        let offset = self.head % self.size;
        // A range never wraps: one that would cross the end starts at 0.
        let skip = if offset + len > self.size {
            self.size - offset
        } else {
            0
        };
        if self.head + skip + len - self.tail > self.size {
            return None;
        }
        self.head += skip;
        let at = self.head % self.size;
        self.head += len;
        Some(at)
    }

    /// The ranges handed out so far are read by the submission whose timeline value is `value`.
    pub fn submitted(&mut self, value: u64) {
        if self.head != self.in_flight.back().map_or(self.tail, |s| s.1) {
            self.in_flight.push_back((value, self.head));
        }
    }

    /// Gives back the ranges of submissions whose value is at most `done`.
    pub fn release(&mut self, done: u64) {
        while let Some(&(value, end)) = self.in_flight.front() {
            if value > done {
                break;
            }
            self.tail = end;
            self.in_flight.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_in_use_never_overlap_and_a_full_ring_has_no_room() {
        let mut ring = Ring::new(64);
        assert_eq!(ring.alloc(20), Some(0));
        assert_eq!(ring.alloc(4), Some(32));
        assert_eq!(ring.alloc(16), Some(48));
        assert_eq!(ring.alloc(4), None);
    }

    #[test]
    fn ranges_are_reused_once_the_submission_reading_them_completes() {
        let mut ring = Ring::new(64);
        ring.alloc(32).unwrap();
        ring.submitted(1);
        ring.alloc(32).unwrap();
        ring.submitted(2);
        ring.release(0);
        assert_eq!(ring.alloc(16), None);
        ring.release(1);
        assert_eq!(ring.alloc(32), Some(0));
        assert_eq!(ring.alloc(16), None);
    }

    #[test]
    fn ranges_not_yet_submitted_are_kept() {
        let mut ring = Ring::new(64);
        ring.alloc(64).unwrap();
        ring.release(u64::MAX);
        assert_eq!(ring.alloc(16), None);
        ring.submitted(5);
        ring.release(5);
        assert_eq!(ring.alloc(64), Some(0));
    }

    #[test]
    fn a_range_that_would_cross_the_end_starts_at_zero() {
        let mut ring = Ring::new(64);
        ring.alloc(48).unwrap();
        ring.submitted(1);
        ring.release(1);
        assert_eq!(ring.alloc(32), Some(0));
        // The skipped end, 48..64, stays taken until the range at 0 is given back.
        assert_eq!(ring.alloc(32), None);
        assert_eq!(ring.alloc(16), Some(32));
    }

    #[test]
    fn a_range_larger_than_the_ring_has_no_room() {
        assert_eq!(Ring::new(64).alloc(65), None);
    }
}
