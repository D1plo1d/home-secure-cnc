// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2016-2018  Kevin O'Connor <kevin@koconnor.net>
//
// What a board's clock says at what time, as Klipper's klippy/clocksync.py works it out
// (https://www.klipper3d.org), rewritten in Rust. Times are in seconds here too.

/// How much a new reading counts.
const DECAY: f64 = 1.0 / 30.0;
/// The quickest answer so far is taken for that for so long: this much more each second.
const AGES: f64 = 0.000_010 / 3600.0;

/// The clock of the board.
pub struct Clock {
    /// Ticks a second that it is said to have.
    nominal: f64,
    quickest: f64,
    quickest_at: f64,
    time: f64,
    time_spread: f64,
    clock: f64,
    together: f64,
    off: f64,
    off_at: f64,
    /// At this time it says this, and goes this fast.
    now: (f64, f64, f64),
    /// The last it said, with what has wrapped round.
    last: u64,
    count: u32,
}

impl Clock {
    pub fn new(nominal: f64) -> Self {
        Self {
            nominal,
            quickest: 999_999_999.9,
            quickest_at: 0.0,
            time: 0.0,
            time_spread: 0.0,
            clock: 0.0,
            together: 0.0,
            off: 0.0,
            off_at: 0.0,
            now: (0.0, 0.0, nominal),
            last: 0,
            count: 0,
        }
    }

    /// How often it has been heard.
    pub fn count(&self) -> u32 {
        self.count
    }

    /// The board has said `said`, when asked at `sent`, and that was heard at `heard`.
    pub fn hear(&mut self, said: u32, sent: f64, heard: f64) {
        self.count += 1;
        if self.count == 1 {
            self.last = u64::from(said);
            let clock = self.last as f64;
            (self.time, self.clock) = (sent, clock);
            (self.off, self.off_at) = ((0.001 * self.nominal) * (0.001 * self.nominal), sent);
            self.now = (sent, clock, self.nominal);
            return;
        }
        self.last = self.widen(said);
        let clock = self.last as f64;
        let half = 0.5 * (heard - sent);
        if half < self.quickest + (sent - self.quickest_at) * AGES {
            (self.quickest, self.quickest_at) = (half, sent);
        }
        let expected = (sent - self.time) * self.now.2 + self.clock;
        let differs = (clock - expected) * (clock - expected);
        let much = 0.000_500 * self.nominal;
        if differs > 25.0 * self.off && differs > much * much {
            if clock > expected && sent < self.off_at + 10.0 {
                // The question took long to get there.
                return;
            }
            self.off = (0.001 * self.nominal) * (0.001 * self.nominal);
        } else {
            self.off_at = sent;
            self.off = (1.0 - DECAY) * (self.off + differs * DECAY);
        }
        let (dt, dc) = (sent - self.time, clock - self.clock);
        self.time += DECAY * dt;
        self.clock += DECAY * dc;
        self.time_spread = (1.0 - DECAY) * (self.time_spread + dt * dt * DECAY);
        self.together = (1.0 - DECAY) * (self.together + dt * dc * DECAY);
        // Two readings close together say little about how fast it goes: a crystal is within
        // a hundredth of what it is said to be, and usually far closer.
        let speed = match self.time_spread > 0.01 {
            true => self.together / self.time_spread,
            false => self.nominal,
        };
        let speed = speed.clamp(0.98 * self.nominal, 1.02 * self.nominal);
        self.now = (self.time + self.quickest, self.clock, speed);
    }

    /// All of a reading that has wrapped round, if it is at most some seconds from the last.
    pub fn widen(&self, said: u32) -> u64 {
        let on = said.wrapping_sub(self.last as u32) as i32;
        self.last.wrapping_add_signed(i64::from(on))
    }

    /// What it says at a time.
    pub fn at(&self, time: f64) -> u64 {
        let (at, clock, speed) = self.now;
        (clock + (time - at) * speed).max(0.0) as u64
    }

    /// When it says that.
    pub fn when(&self, clock: u64) -> f64 {
        let (at, from, speed) = self.now;
        at + (clock as f64 - from) / speed
    }

    /// Ticks a second.
    pub fn speed(&self) -> f64 {
        self.now.2
    }
}
