// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::SAMPLE_HZ;
use crate::shaper::{IMPULSES, Shaper};
use libm::{ceilf, roundf};

/// Samples kept of an axis at most: 102 ms.
pub(crate) const KEPT: usize = 1024;
/// Room for what all of them keep together, with every filter as long as it may be. Each gets as
/// much of it as its filter needs, so less is enough for what printers have: [`crate::Filters`].
pub(crate) const ALL: usize = 4 * KEPT + HALF_WINDOW;
/// Longest half of the extruder's smoothing window, in samples.
pub(crate) const HALF_WINDOW: usize = 256;

/// The last positions of an axis, by their low 32 bits. Only differences
/// between them are used, and no axis goes 2 m in 100 ms.
///
/// They are in the room that all have together, in a part of it that is only this one's.
#[derive(Clone, Copy, Debug)]
struct Past {
    from: usize,
    len: usize,
    at: usize,
}

impl Past {
    /// Nowhere yet.
    const NONE: Self = Self {
        from: 0,
        len: 1,
        at: 0,
    };

    /// So many of them, behind what the others have. `false` if there is no room for that.
    fn take(&mut self, len: usize, used: &mut usize, room: usize) -> bool {
        (self.from, self.len, self.at) = (*used, len, 0);
        *used += len;
        *used <= room
    }

    fn fill(&self, room: &mut [i32], position: i64) {
        room[self.from..][..self.len].fill(position as i32);
    }

    fn push(&mut self, room: &mut [i32], position: i64) {
        self.at += 1;
        if self.at == self.len {
            self.at = 0;
        }
        room[self.from + self.at] = position as i32;
    }

    /// The position `ago` samples back.
    fn ago(&self, room: &[i32], ago: usize) -> i32 {
        let at = match self.at.checked_sub(ago) {
            Some(at) => at,
            None => self.at + self.len - ago,
        };
        room[self.from + at]
    }
}

/// Input shaping of one axis, with a delay that keeps the axes in step.
#[derive(Clone, Debug)]
pub(crate) struct Shaped {
    past: Past,
    /// How many samples ago, and what share in 2^-30. An impulse that comes between two
    /// samples is shared between them, so that it comes at its very moment.
    taps: [(usize, i32); 2 * IMPULSES],
    /// How many of them there are.
    count: usize,
}

/// How late the slowest of these runs on average, in samples, and how long the longest of the
/// shapers takes: the axes wait for each other, so that all stay in step.
pub(crate) fn lateness(shapers: &[Shaper; 3], smooth: f32) -> (usize, u32) {
    let lags = shapers.iter().map(|s| ceilf(s.lag()) as usize);
    let impulses = shapers.iter().flat_map(|s| s.impulses);
    (
        lags.fold(Smoothed::lag(smooth), usize::max),
        impulses
            .map(|(delay, _)| ceilf(delay * SAMPLE_HZ as f32) as u32)
            .fold(0, u32::max),
    )
}

/// How long ago each impulse of a shaper is that comes out `lag` samples late on average, in
/// samples, and its share. An impulse between two samples is shared between them.
fn taps(shaper: &Shaper, lag: usize) -> Option<([(usize, i32); 2 * IMPULSES], usize)> {
    const WHOLE: i32 = 1 << 30;
    let early = lag as f32 - shaper.lag();
    let mut taps = [(0, 0); 2 * IMPULSES];
    let mut count = 0;
    let mut rest = WHOLE;
    for (delay, share) in shaper
        .impulses
        .into_iter()
        .filter(|(_, share)| *share > 0.0)
    {
        let samples = early + delay * SAMPLE_HZ as f32;
        if !(samples >= 0.0 && samples < (KEPT - 1) as f32) {
            return None;
        }
        let before = samples as usize;
        let between = samples - before as f32;
        for (ago, share) in [
            (before, share * (1.0 - between)),
            (before + 1, share * between),
        ] {
            let share = roundf(share * WHOLE as f32) as i32;
            if share > 0 {
                taps[count] = (ago, share);
                count += 1;
                rest -= share;
            }
        }
    }
    // The first takes what rounding leaves, so that the shares add up to exactly one
    // and an axis at rest is exactly where it should be.
    taps[0].1 += rest;
    Some((taps, count))
}

impl Shaped {
    /// `lag` is how late the axis should run on average, in samples. The shaper has to
    /// [fit](Self::fits), or nothing is shaped.
    ///
    /// It needs [room](Self::take) before anything else.
    pub(crate) fn new(shaper: &Shaper, lag: usize) -> Self {
        let (taps, count) = taps(shaper, lag).unwrap_or(([(0, 1 << 30); 2 * IMPULSES], 1));
        Self {
            past: Past::NONE,
            taps,
            count,
        }
    }

    /// Takes as much of the room behind `used` as it needs now.
    fn take(&mut self, used: &mut usize, room: usize) -> bool {
        let oldest = self.taps[..self.count].iter().map(|(ago, _)| *ago).max();
        self.past.take(oldest.unwrap_or(0) + 1, used, room)
    }

    /// Whether there is room for a shaper.
    pub(crate) fn fits(shaper: &Shaper, lag: usize) -> bool {
        taps(shaper, lag).is_some()
    }

    /// Shapes in another way from now on. What it has seen so far is forgotten: call
    /// [`Self::reset`]. `false` if there is no room for it.
    pub(crate) fn set(&mut self, shaper: &Shaper, lag: usize) -> bool {
        let Some((taps, count)) = taps(shaper, lag) else {
            return false;
        };
        (self.taps, self.count) = (taps, count);
        true
    }

    pub(crate) fn reset(&mut self, room: &mut [i32], position: i64) {
        self.past.fill(room, position);
    }

    pub(crate) fn next(&mut self, room: &mut [i32], position: i64) -> i64 {
        self.past.push(room, position);
        let now = position as i32;
        let mut sum = 0i64;
        for &(ago, share) in &self.taps[..self.count] {
            let behind = self.past.ago(room, ago).wrapping_sub(now);
            sum = sum.wrapping_add(i64::from(behind) * i64::from(share));
        }
        position.wrapping_add((sum + (1 << 29)) >> 30)
    }
}

/// Shares `room` out between all filters, so many numbers. `false` if it is not enough: nobody may
/// go on with them then.
pub(crate) fn share_out(axes: &mut [Shaped; 3], extruder: &mut Smoothed, room: usize) -> bool {
    let mut used = 0;
    axes.iter_mut().all(|axis| axis.take(&mut used, room)) && extruder.take(&mut used, room)
}

/// The extruder's smoothing: a weighted average over a window, heaviest in the
/// middle. Pressure advance asks for sudden jumps; this spreads them out.
///
/// The triangle is made of two plain running averages one after the other, so
/// that a sample costs the same however long the window is. The sums are whole
/// numbers, so they never drift.
#[derive(Clone, Debug)]
pub(crate) struct Smoothed {
    past: Past,
    delay: usize,
    half: usize,
    first: i64,
    middle: Past,
    second: i64,
}

impl Smoothed {
    /// Samples a window of `seconds` makes the extruder late by.
    pub(crate) fn lag(seconds: f32) -> usize {
        Self::half(seconds) - 1
    }

    fn half(seconds: f32) -> usize {
        (roundf(0.5 * seconds * SAMPLE_HZ as f32) as usize).max(1)
    }

    /// Nothing is smoothed if the window or the lag is longer than the samples kept: see
    /// [`Self::fits`].
    ///
    /// It needs [room](Self::take) before anything else.
    pub(crate) fn new(seconds: f32, lag: usize) -> Self {
        let mut new = Self {
            past: Past::NONE,
            delay: 0,
            half: 1,
            first: 0,
            middle: Past::NONE,
            second: 0,
        };
        new.set(seconds, lag);
        new
    }

    /// Takes as much of the room behind `used` as it needs with any window that [`Self::set_window`]
    /// can give it.
    fn take(&mut self, used: &mut usize, room: usize) -> bool {
        let all = self.delay + self.half;
        self.past.take(all + 1, used, room)
            && self.middle.take(all.min(HALF_WINDOW - 1) + 1, used, room)
    }

    /// Whether there is room for that.
    pub(crate) fn fits(seconds: f32, lag: usize) -> bool {
        Self::sides(seconds, lag).is_some()
    }

    /// How late it is, and half of its window.
    fn sides(seconds: f32, lag: usize) -> Option<(usize, usize)> {
        let half = Self::half(seconds);
        let delay = lag.checked_sub(half - 1)?;
        (half < HALF_WINDOW && delay + half < KEPT).then_some((delay, half))
    }

    /// The same with another window, at rest: say where it is afterwards.
    pub(crate) fn set_window(&mut self, seconds: f32) {
        let room = (self.delay + self.half).min(HALF_WINDOW - 1);
        let half = Self::half(seconds).min(room);
        // It stays as late as it was.
        self.delay = self.delay + self.half - half;
        self.half = half;
    }

    /// The same, and as late as `lag` says. `false` if there is no room for it, and nothing
    /// has changed then.
    pub(crate) fn set(&mut self, seconds: f32, lag: usize) -> bool {
        let Some(sides) = Self::sides(seconds, lag) else {
            return false;
        };
        (self.delay, self.half) = sides;
        true
    }

    pub(crate) fn reset(&mut self, room: &mut [i32], position: i64) {
        self.past.fill(room, position);
        self.middle.fill(room, position);
        self.first = position.wrapping_mul(self.half as i64);
        self.second = self.first;
    }

    pub(crate) fn next(&mut self, room: &mut [i32], position: i64) -> i64 {
        let half = self.half as i64;
        let average = |sum: i64| (sum + half / 2).div_euclid(half);

        self.past.push(room, position);
        let change = self
            .past
            .ago(room, self.delay)
            .wrapping_sub(self.past.ago(room, self.delay + self.half));
        self.first = self.first.wrapping_add(i64::from(change));
        let middle = average(self.first);

        self.middle.push(room, middle);
        let change = self
            .middle
            .ago(room, 0)
            .wrapping_sub(self.middle.ago(room, self.half));
        self.second = self.second.wrapping_add(i64::from(change));
        average(self.second)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At an even speed a shaped axis is just as late as the others, also where its impulses
    /// come between two samples.
    #[test]
    fn every_axis_is_as_late_as_the_others() {
        // 300 mm/s, in units for each sample.
        let speed = 31_457i64;
        for (name, hertz) in [
            ("mzv", 43.7),
            ("zv", 61.3),
            ("ei", 38.9),
            ("3hump_ei", 71.0),
        ] {
            let shaper = Shaper::named(name, None, hertz, 0.1).unwrap();
            let lag = 220;
            assert!(Shaped::fits(&shaper, lag));
            let mut axis = Shaped::new(&shaper, lag);
            let (mut room, mut used) = (alloc::vec![0; KEPT], 0);
            assert!(axis.take(&mut used, room.len()));
            for i in 0..2000 {
                let shaped = axis.next(&mut room, i * speed);
                let off = shaped - (i - lag as i64) * speed;
                // A nanometre is about a unit.
                assert!(i < 1000 || off.abs() < 20, "{name}: {off}");
            }
        }
    }
}
