use luna_ecs::{ChannelId, Component, Entity, Registry, component};

/// `Timer::flags`: start again after firing instead of finishing.
pub const TIMER_REPEAT: u32 = 1;
/// `Timer::flags`: not ticked.
pub const TIMER_PAUSED: u32 = 2;
/// `Timer::flags`: `remaining` and `period` count fixed steps instead of seconds.
pub const TIMER_STEPS: u32 = 4;
/// `Timer::flags`: a one-shot timer that fired; not ticked until cleared.
pub const TIMER_DONE: u32 = 8;

component! {
    /// A countdown ticked once per fixed step by `luna.logic.timers`: `remaining` drops by
    /// `FixedTime.dt` seconds each step, or, when `flags` has `TIMER_STEPS`, by 1, so that
    /// `remaining` and `period` count fixed steps instead of seconds. When `remaining` runs out the timer fires: `fired` grows and a
    /// [`TimerFired`] record is sent. A repeating timer adds `period` to `remaining` (firing
    /// once per period that ended this step, or once per step for a `period` of 0 or less);
    /// a one-shot timer sets `TIMER_DONE`.
    pub struct Timer {
        pub remaining: f32,
        pub period: f32,
        #[flags(
            repeat = TIMER_REPEAT,
            paused = TIMER_PAUSED,
            steps = TIMER_STEPS,
            done = TIMER_DONE,
        )]
        pub flags: u32,
        pub fired: u32,
    }
    flags: ROLLBACK
}

component! {
    /// Sent to the `luna-logic::TimerFired` channel when `entity`'s timer fires: `count` periods
    /// ended in this step, `fired` is the timer's total after it.
    pub struct TimerFired {
        pub entity: Entity,
        pub count: u32,
        pub fired: u32,
    }
}

impl Timer {
    /// Fires once after `seconds`.
    pub fn once(seconds: f32) -> Timer {
        Timer {
            remaining: seconds,
            period: seconds,
            flags: 0,
            fired: 0,
        }
    }

    /// Fires every `period` seconds, the first time after one period.
    pub fn repeating(period: f32) -> Timer {
        Timer {
            flags: TIMER_REPEAT,
            ..Timer::once(period)
        }
    }

    /// Advances by one fixed step of `dt` seconds and returns how many periods ended.
    pub fn tick(&mut self, dt: f32) -> u32 {
        if self.flags & (TIMER_PAUSED | TIMER_DONE) != 0 {
            return 0;
        }
        // A thousandth of a step of slack, so periods that are whole multiples of `dt` end on
        // the expected step despite f32 rounding.
        let (dt, slack) = if self.flags & TIMER_STEPS != 0 {
            (1.0, 0.0)
        } else {
            (dt, dt * 1e-3)
        };
        self.remaining -= dt;
        let mut n = 0;
        while self.remaining <= slack {
            n += 1;
            if self.flags & TIMER_REPEAT == 0 {
                self.flags |= TIMER_DONE;
                self.remaining = 0.0;
                break;
            }
            if self.period <= 0.0 {
                self.remaining = 0.0;
                break;
            }
            self.remaining += self.period;
        }
        self.fired += n;
        n
    }
}

impl TimerFired {
    pub fn from_bytes(b: &[u8]) -> TimerFired {
        crate::read_record(b)
    }
}

/// The `TimerFired` channel. Panics if `luna.logic` never loaded in this Registry.
pub fn timer_channel(registry: &Registry) -> ChannelId {
    registry
        .channel_id(TimerFired::NAME)
        .expect("luna.logic registers the TimerFired channel at load")
}
