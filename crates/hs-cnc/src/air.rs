// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2025  Prusa Research a.s.
//
// When the fans of a chamber go, and how fast, is as Prusa-Firmware-Buddy 9.2.0 has it (src/feature/chamber,
// chamber_filtration, xbuddy_extension and bed_fan, https://github.com/prusa3d/Prusa-Firmware-Buddy), and what the
// sections are called is from github.com/hyiger/coreone-indx-klipper. Rewritten in Rust.

//! The air in a machine that is closed: how warm it is to be, what is taken out of it, and what happens if it gets
//! too hot. And whether fans turn that should.
//!
//! What cools a chamber is its fans, and what warms it the bed. `M141 S40` says how warm it is to be at most. Until
//! somebody says how fast they are to go, the fans see to that themselves.

use crate::extra::EXTRAS;

/// The most numbers that `M106 P3` and the like have.
pub const FAN_NUMBERS: usize = 8;
/// What there is to know of fans: the part's, the nozzle's own, and those of [`Extras::all`](crate::Extras).
pub const FANS: usize = 2 + EXTRAS;
/// Nobody knows how fast one turns; and it does not. Everything else is how many turns a minute, and one more.
pub const UNKNOWN: u16 = 0;
/// See [`UNKNOWN`].
pub const STILL: u16 = 1;

/// `[chamber_cooling]`, `[chamber_filtration]` and `[chamber_protection]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    /// The sensor.
    pub sensor: u8,
    /// The fans that cool it, as bits of [`Extras::all`](crate::Extras), and how fast they go at most by themselves.
    pub cools: (u32, f32),
    /// The warmest that somebody may ask for, °C.
    pub most: f32,
    /// How much warmer it is than the sensor says while the bed is hot: Prusa's number, and for which temperature of the
    /// chamber that is. Zero if it is not.
    pub warmer: [f32; 2],
    /// The fans with a filter, and how fast they go while that is needed, and after.
    pub filters: Option<Filter>,
    /// The fans that go as fast as they can when it is too hot. From when on, from when on everything
    /// that heats is off, and until when, °C.
    pub protects: Option<(u32, [f32; 3])>,
}

/// `[chamber_filtration]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Filter {
    /// Its fans, as bits.
    pub fans: u32,
    /// How fast while something gives off fumes, and after a job.
    pub speeds: [f32; 2],
    /// How long after, in seconds.
    pub after: u32,
    /// For whatever filament.
    pub always: bool,
}

/// What somebody says about the air.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Say {
    /// `M141`: how warm the chamber may be, °C. Zero is for whatever it is.
    Target(f32),
    /// `M147` and `M148`: whether this job needs a filter.
    Filters(bool),
    /// `M106 P3 R`: this fan sees to itself again.
    Itself(u8),
    /// `M106 P3 N40 G10`: how fast at least, and how much faster for each degree that is too much, in 255ths.
    Ramp(Option<f32>, Option<f32>),
    /// `M106 P5 R A255 B10 C5`: what is under the bed goes by how far that is from where it should be, or the
    /// chamber: the most, in 255ths, and for how many degrees it goes that fast.
    UnderBed(u8, [f32; 3]),
}

/// How the rest is, for that.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Now {
    /// What the sensor says, and the bed is and should be, and the hottest nozzle, °C.
    pub chamber: f32,
    pub bed: [f32; 2],
    pub nozzle: f32,
    /// Whether there is a job, and whether that gives off fumes.
    pub job: bool,
    pub fumes: bool,
}

/// How hot the chamber is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hot {
    /// As it should.
    #[default]
    No,
    /// All fans go to get it cooler.
    TooHot,
    /// Everything that heats is off.
    FarTooHot,
}

/// All that goes on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Climate {
    pub target: f32,
    /// See [`Say::Ramp`]. Until somebody says so it goes by a sum of how much too warm it is, as older files expect.
    ramp: Option<[f32; 2]>,
    /// What the fans were at last, in 255ths.
    last: f32,
    /// The fans that somebody has set, as bits.
    by_hand: u32,
    under: Option<(u8, [f32; 3])>,
    pub hot: Hot,
    filters: Option<bool>,
    /// This job has needed the filter.
    needed: bool,
    /// For how long nobody has, in seconds.
    since: Option<u32>,
    job: bool,
    /// What each fan is to do, for those that see to themselves.
    wants: [Option<f32>; EXTRAS],
    /// Tenths of a second until the next look.
    wait: u8,
}

/// One that goes gets at least that, and to begin with so much.
const LEAST: f32 = 40.0 / 255.0;
const BEGINS: f32 = 100.0 / 255.0;
/// A nozzle colder than this gives off nothing, °C.
const COLD: f32 = 70.0;
/// How warm a room is for that a chamber counts as warmer than its sensor says, and a bed at its hottest, °C.
const ROOM: f32 = 20.0;
const BED: f32 = 120.0;

impl Climate {
    pub const NEW: Self = Self {
        target: 0.0,
        ramp: None,
        last: 0.0,
        by_hand: 0,
        under: None,
        hot: Hot::No,
        filters: None,
        needed: false,
        since: None,
        job: false,
        wants: [None; EXTRAS],
        wait: 0,
    };

    pub fn say(&mut self, say: Say) {
        match say {
            Say::Target(target) => self.target = target,
            Say::Filters(filters) => {
                self.filters = Some(filters);
                if !filters {
                    (self.needed, self.since) = (false, None);
                }
            }
            Say::Itself(fan) => {
                self.by_hand &= !(1 << fan);
                self.under = self.under.filter(|(at, _)| *at != fan);
            }
            Say::Ramp(least, slope) => {
                let [was_least, was_slope] = self.ramp.unwrap_or([0.0, 10.0]);
                self.ramp = Some([least.unwrap_or(was_least), slope.unwrap_or(was_slope)]);
            }
            Say::UnderBed(fan, how) => {
                self.by_hand &= !(1 << fan);
                self.under = Some((fan, how));
            }
        }
    }

    /// A job begins, or is over: the fans see to themselves.
    pub fn begins(&mut self) {
        (self.ramp, self.by_hand, self.filters) = (None, 0, None);
    }

    /// Somebody has set that fan.
    pub fn by_hand(&mut self, fan: usize) {
        if fan < EXTRAS {
            self.by_hand |= 1 << fan;
        }
    }

    /// What that fan is to do, if it sees to itself, or if it is too hot for whatever anybody has said.
    pub fn wants(&self, fan: usize) -> Option<f32> {
        self.wants.get(fan).copied().flatten()
    }

    /// How warm the chamber is, by what its sensor says and how hot the bed is, °C.
    pub fn is(air: &Air, chamber: f32, bed: f32) -> f32 {
        let [gain, most] = air.warmer;
        if gain <= 0.0 || bed <= chamber || chamber <= ROOM {
            return chamber;
        }
        let part = gain / ((BED - ROOM) * libm::sqrtf(most - ROOM));
        chamber + part * (bed - chamber) * libm::sqrtf(chamber - ROOM)
    }

    /// To be called ten times a second.
    pub fn tick(&mut self, air: Option<&Air>, now: &Now) {
        if now.job != self.job {
            // What a job has said goes with it.
            self.job = now.job;
            if !now.job {
                self.begins();
                (self.target, self.under) = (0.0, None);
                self.needed = false;
            }
        }
        if let Some(wait) = self.wait.checked_sub(1) {
            self.wait = wait;
            return;
        }
        self.wait = 9;
        let before = core::mem::replace(&mut self.wants, [None; EXTRAS]);
        let is = air.map_or(0.0, |air| Self::is(air, now.chamber, now.bed[0]));
        if let Some(air) = air {
            self.see_to(air, now, is, &before);
        }
        if let Some((fan, [most, bed, chamber])) = self.under {
            let least = 25.0f32;
            let far = match () {
                () if chamber > 0.0 && self.target > 0.0 => (self.target - is) / chamber,
                () if bed > 0.0 && now.bed[1] > 0.0 => (now.bed[1] - now.bed[0]) / bed,
                () => 0.0,
            };
            let goes = (least + (most - least) * far).clamp(least, most.max(least));
            self.wants[usize::from(fan)] = Some(goes / 255.0);
        }
    }

    fn see_to(&mut self, air: &Air, now: &Now, is: f32, before: &[Option<f32>; EXTRAS]) {
        let (cools, most) = (air.cools.0, air.cools.1 * 255.0);
        // More air has to go through a filter for the same.
        let through = air.filters.is_some_and(|it| it.fans & cools != 0);
        self.last = match self.ramp {
            _ if self.target <= 0.0 => 0.0,
            None => (self.last + 1.5 * (is - self.target)).clamp(0.0, most),
            Some([least, slope]) => {
                let more = if through { 3.0 } else { 1.0 };
                let wants = ((is - self.target).max(0.0) * slope + least) * more;
                // Not on and off all the time.
                match wants < 26.0 || wants < 38.0 && self.last == 0.0 {
                    true => 0.0,
                    false => wants.min(most),
                }
            }
        };
        let filter = air.filters.map_or(0.0, |it| self.filter(&it, now));
        let is_hot = match air.protects {
            Some((_, [hot, far, _])) if is >= hot => Hot::TooHot.max(match is >= far {
                true => Hot::FarTooHot,
                false => self.hot,
            }),
            Some((_, [.., again])) if is >= again => self.hot,
            _ => Hot::No,
        };
        self.hot = is_hot;
        let all = cools | air.filters.map_or(0, |it| it.fans);
        for (i, wants) in self.wants.iter_mut().enumerate() {
            let bit = 1u32 << i;
            if self.hot > Hot::No && air.protects.is_some_and(|(fans, _)| fans & bit != 0) {
                *wants = Some(1.0);
                continue;
            }
            if all & bit == 0 || self.by_hand & bit != 0 {
                continue;
            }
            let mut goes: f32 = 0.0;
            if cools & bit != 0 {
                goes = self.last / 255.0;
            }
            if air.filters.is_some_and(|it| it.fans & bit != 0) {
                goes = goes.max(filter);
            }
            let least = match before[i] {
                _ if goes <= 0.0 => 0.0,
                Some(was) if was > 0.0 => LEAST,
                _ => BEGINS,
            };
            *wants = Some(goes.max(least));
        }
    }

    /// How fast the air goes through the filter.
    fn filter(&mut self, filter: &Filter, now: &Now) -> f32 {
        let needs = self.filters.unwrap_or(filter.always || now.fumes);
        if needs && now.nozzle > COLD {
            self.needed = true;
            self.since = Some(0);
        }
        if self.needed && now.job {
            // Even while no nozzle is hot for a moment.
            self.since = Some(0);
            return filter.speeds[0];
        }
        match self.since {
            Some(since) if since < filter.after => {
                self.since = Some(since + 1);
                filter.speeds[1]
            }
            _ => {
                (self.since, self.needed) = (None, false);
                0.0
            }
        }
    }
}

/// For how long a fan may stand still that should turn, in tenths of a second.
const STARTS: u8 = 50;
/// What only goes for some of the time cannot be told by its pulses.
const ALL: f32 = 0.99;

/// Whether fans turn that should.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turning {
    still: [u8; FANS],
    /// Those that do not, as bits.
    pub stuck: u32,
}

impl Turning {
    pub const NEW: Self = Self {
        still: [0; FANS],
        stuck: 0,
    };

    /// To be called ten times a second, with how much each gets and how fast it says that it turns: of `sure`
    /// ones, as bits, also if it only gets some of it. Which of them has just been found not to turn.
    pub fn tick(&mut self, shares: &[f32; FANS], turns: &[u16; FANS], sure: u32) -> Option<usize> {
        let mut found = None;
        for (i, still) in self.still.iter_mut().enumerate() {
            let bit = 1 << i;
            let should = shares[i] >= ALL || shares[i] > 0.0 && sure & bit != 0;
            if turns[i] != STILL || !should {
                *still = 0;
                // It is as it was found until it turns.
                if turns[i] > STILL {
                    self.stuck &= !bit;
                }
                continue;
            }
            *still = still.saturating_add(1);
            if *still >= STARTS && self.stuck & bit == 0 {
                self.stuck |= bit;
                found = found.or(Some(i));
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AIR: Air = Air {
        sensor: 0,
        cools: (0b01, 0.4),
        most: 55.0,
        warmer: [6.0, 60.0],
        filters: Some(Filter {
            fans: 0b10,
            speeds: [0.4, 0.4],
            after: 600,
            always: false,
        }),
        protects: Some((0b11, [60.0, 65.0, 55.0])),
    };

    fn at(chamber: f32) -> Now {
        Now {
            chamber,
            bed: [22.0, 0.0],
            nozzle: 22.0,
            job: true,
            fumes: false,
        }
    }

    fn runs(it: &mut Climate, now: &Now, seconds: u32) {
        (0..seconds * 10).for_each(|_| it.tick(Some(&AIR), now));
    }

    #[test]
    fn it_cools_down_to_what_is_asked_for() {
        let mut it = Climate::NEW;
        runs(&mut it, &at(40.0), 5);
        assert_eq!((it.wants(0), it.wants(2)), (Some(0.0), None));
        // Two degrees too much: a little more every second, and a kick to begin with.
        it.say(Say::Target(38.0));
        runs(&mut it, &at(40.0), 1);
        assert_eq!(it.wants(0), Some(BEGINS));
        runs(&mut it, &at(40.0), 1);
        assert_eq!(it.wants(0), Some(LEAST));
        runs(&mut it, &at(40.0), 60);
        assert_eq!(it.wants(0), Some(0.4));
        runs(&mut it, &at(30.0), 10);
        assert_eq!(it.wants(0), Some(0.0));
        // As newer files say it: 20 for a start, and 10 more for each degree.
        it.say(Say::Ramp(Some(20.0), Some(10.0)));
        runs(&mut it, &at(40.0), 3);
        assert_eq!(it.wants(0), Some(40.0f32.max(20.0 + 20.0) / 255.0));
        runs(&mut it, &at(38.0), 3);
        assert_eq!(it.wants(0), Some(0.0));
        // Somebody sets it, until it is to see to itself again. A job's end does that, too.
        it.by_hand(0);
        runs(&mut it, &at(50.0), 3);
        assert_eq!(it.wants(0), None);
        it.say(Say::Itself(0));
        runs(&mut it, &at(50.0), 3);
        assert!(it.wants(0) > Some(0.3));
        let after = Now {
            job: false,
            ..at(50.0)
        };
        runs(&mut it, &after, 3);
        assert_eq!((it.target, it.wants(0)), (0.0, Some(0.0)));
    }

    #[test]
    fn it_is_warmer_than_its_sensor_says() {
        // With a bed at 120 °C and 60 °C in the chamber it is as Prusa's number says, for all of the difference.
        assert!((Climate::is(&AIR, 60.0, 120.0) - 63.6).abs() < 0.01);
        assert_eq!(Climate::is(&AIR, 60.0, 50.0), 60.0);
        assert_eq!(Climate::is(&AIR, 19.0, 100.0), 19.0);
    }

    #[test]
    fn if_it_is_too_hot_all_fans_go() {
        let mut it = Climate::NEW;
        runs(&mut it, &at(30.0), 1);
        it.by_hand(0);
        runs(&mut it, &at(61.0), 2);
        assert_eq!(
            (it.hot, it.wants(0), it.wants(1)),
            (Hot::TooHot, Some(1.0), Some(1.0))
        );
        runs(&mut it, &at(57.0), 2);
        assert_eq!(it.hot, Hot::TooHot);
        runs(&mut it, &at(66.0), 2);
        assert_eq!(it.hot, Hot::FarTooHot);
        runs(&mut it, &at(61.0), 2);
        assert_eq!(it.hot, Hot::FarTooHot);
        runs(&mut it, &at(54.0), 2);
        assert_eq!((it.hot, it.wants(0)), (Hot::No, None));
    }

    #[test]
    fn fumes_are_filtered_during_a_job_and_after_it() {
        let mut it = Climate::NEW;
        let hot = Now {
            nozzle: 240.0,
            fumes: true,
            ..at(30.0)
        };
        runs(
            &mut it,
            &Now {
                nozzle: 40.0,
                ..hot
            },
            3,
        );
        assert_eq!(it.wants(1), Some(0.0));
        runs(&mut it, &hot, 3);
        assert_eq!(it.wants(1), Some(0.4));
        // Another nozzle is fetched.
        runs(
            &mut it,
            &Now {
                nozzle: 40.0,
                ..hot
            },
            300,
        );
        assert_eq!(it.wants(1), Some(0.4));
        let after = Now {
            nozzle: 40.0,
            job: false,
            fumes: false,
            ..hot
        };
        runs(&mut it, &after, 590);
        assert_eq!(it.wants(1), Some(0.4));
        runs(&mut it, &after, 20);
        assert_eq!(it.wants(1), Some(0.0));
        // Unless the job says otherwise.
        runs(&mut it, &hot, 3);
        it.say(Say::Filters(false));
        runs(&mut it, &hot, 3);
        assert_eq!(it.wants(1), Some(0.0));
    }

    #[test]
    fn what_is_under_the_bed_helps_it_get_warm() {
        let mut it = Climate::NEW;
        it.say(Say::UnderBed(5, [255.0, 10.0, 0.0]));
        let mut now = at(30.0);
        now.bed = [40.0, 100.0];
        runs(&mut it, &now, 2);
        assert_eq!(it.wants(5), Some(1.0));
        now.bed = [95.0, 100.0];
        runs(&mut it, &now, 2);
        assert!((it.wants(5).unwrap() - 140.0 / 255.0).abs() < 0.001);
        now.bed = [101.0, 100.0];
        runs(&mut it, &now, 2);
        assert_eq!(it.wants(5), Some(25.0 / 255.0));
    }

    #[test]
    fn a_fan_that_does_not_turn_is_found() {
        let mut it = Turning::NEW;
        let (mut shares, mut turns) = ([0.0; FANS], [UNKNOWN; FANS]);
        let run = |it: &mut Turning, shares: &_, turns: &_, n: u32| {
            (0..n).find_map(|_| it.tick(shares, turns, 0b100))
        };
        // Nobody knows.
        (shares[1], turns[2], shares[2]) = (1.0, STILL, 0.2);
        assert_eq!(run(&mut it, &shares, &turns, 49), None);
        assert_eq!(run(&mut it, &shares, &turns, 9), Some(2));
        assert_eq!((run(&mut it, &shares, &turns, 99), it.stuck), (None, 0b100));
        turns[2] = 900;
        run(&mut it, &shares, &turns, 1);
        assert_eq!(it.stuck, 0);
        // One that only gets half of it may say anything.
        (shares[1], turns[1]) = (0.5, STILL);
        assert_eq!(run(&mut it, &shares, &turns, 999), None);
        shares[1] = 1.0;
        turns[1] = 3000;
        assert_eq!(run(&mut it, &shares, &turns, 999), None);
        turns[1] = STILL;
        assert_eq!(run(&mut it, &shares, &turns, 999), Some(1));
    }
}
