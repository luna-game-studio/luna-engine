use std::time::Duration;

use web_time::Instant;

/// Frame clock: the time between the last two frames and the total since start.
#[derive(Debug, Clone, Copy)]
pub struct Time {
    pub delta: Duration,
    pub elapsed: Duration,
    /// Number of ticks so far.
    pub frame: u64,
    last: Instant,
}

impl Time {
    pub fn new(start: Instant) -> Self {
        Self {
            delta: Duration::ZERO,
            elapsed: Duration::ZERO,
            frame: 0,
            last: start,
        }
    }

    pub fn tick(&mut self, now: Instant) {
        self.delta = now.saturating_duration_since(self.last);
        self.elapsed += self.delta;
        self.frame += 1;
        self.last = now;
    }

    pub fn delta_secs(&self) -> f32 {
        self.delta.as_secs_f32()
    }
}
