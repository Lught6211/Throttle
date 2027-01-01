//! The brain of the watchdog. Remembers old values and decides what to put back.
//! There are no Windows calls and no real clock in here, so tests can check every case.

use crate::gpu::{Control, Settings};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Nothing of ours is active.
    Idle,
    /// A change is on and waits for your OK.
    Waiting { until: Instant },
    /// You confirmed the change.
    On,
}

#[derive(Debug, Clone)]
pub struct Rules {
    stage: Stage,
    /// Values from before our first change. Used when something breaks.
    original: Settings,
    /// Values from before the change that waits for an OK.
    before_last: Settings,
    /// Everything we have turned on and that should be active now.
    live: Settings,
    /// Same, but without the change that waits for an OK.
    confirmed: Settings,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            stage: Stage::Idle,
            original: Settings::default(),
            before_last: Settings::default(),
            live: Settings::default(),
            confirmed: Settings::default(),
        }
    }
}

impl Rules {
    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// What should be active because of us.
    pub fn live(&self) -> &Settings {
        &self.live
    }

    /// Call this BEFORE writing anything. It saves the old values.
    /// From here on the change counts as active, even if the write fails halfway.
    pub fn before_change(&mut self, now: &Settings, change: &Settings, until: Instant) {
        let old = now.only_where(change);
        self.original.fill_from(&old);
        // Two changes without an OK in between: go back to before the first one.
        self.before_last.fill_from(&old);
        let mut live = change.clone();
        live.fill_from(&self.live);
        self.live = live;
        self.stage = Stage::Waiting { until };
    }

    /// Values from an earlier session are on already. From now on we look after them.
    pub fn adopt(&mut self, now: &Settings, old: &Settings) {
        self.live = now.only_where(old);
        self.confirmed = self.live.clone();
        self.original = old.clone();
        self.before_last = Settings::default();
        self.stage = Stage::On;
    }

    /// This control did not take the value, so do not expect it to be on.
    pub fn leave_out(&mut self, c: Control) {
        self.live.remove(c);
        self.before_last.remove(c);
    }

    /// Start the countdown again. Used after the write is done, because that takes a moment.
    pub fn wait_until(&mut self, until: Instant) {
        if let Stage::Waiting { until: u } = &mut self.stage {
            *u = until;
        }
    }

    /// You pressed keep. False if it came too late or there was nothing to keep.
    pub fn confirm(&mut self, now: Instant) -> bool {
        match self.stage {
            Stage::Waiting { until } if now < until => {
                self.stage = Stage::On;
                self.confirmed = self.live.clone();
                self.before_last = Settings::default();
                true
            }
            _ => false,
        }
    }

    pub fn is_too_late(&self, now: Instant) -> bool {
        matches!(self.stage, Stage::Waiting { until } if now >= until)
    }

    /// What to write to get rid of the last change only.
    pub fn undo_last(&mut self) -> Settings {
        if !matches!(self.stage, Stage::Waiting { .. }) {
            return self.undo_all();
        }
        if self.confirmed.is_empty() {
            return self.undo_all();
        }
        self.live = self.confirmed.clone();
        self.stage = Stage::On;
        std::mem::take(&mut self.before_last)
    }

    /// What to write to get back to before Throttle touched anything.
    pub fn undo_all(&mut self) -> Settings {
        std::mem::take(self).original
    }

    /// Default values are on, so there is nothing to undo any more.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// Counts bad checks in a row, so one hiccup does not trigger anything.
#[derive(Debug)]
pub struct Strikes {
    limit: u32,
    count: u32,
}

impl Strikes {
    pub fn new(limit: u32) -> Self {
        Self { limit, count: 0 }
    }

    /// True when it was bad `limit` times in a row. Starts over after that.
    pub fn add(&mut self, bad: bool) -> bool {
        self.count = if bad { self.count + 1 } else { 0 };
        if self.count >= self.limit {
            self.count = 0;
            return true;
        }
        false
    }
}

/// Keeps the wait time in a sane range, no matter what the app asks for.
pub fn confirm_time(secs: u64) -> Duration {
    Duration::from_secs(secs.clamp(1, 120))
}
