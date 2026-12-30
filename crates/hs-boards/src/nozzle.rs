// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026  Prusa Research a.s.
//
// How hot the tip of an INDX's nozzle is by how hot it looks from the side, and how hot it has to be by what it has been
// given, is as Prusa-Firmware-Buddy 9.2.0 has it (src/feature/indx_hotend_temp_model,
// https://github.com/prusa3d/Prusa-Firmware-Buddy). When it counts as wrong is hyiger's klippy/extras/indx_hotend_model.py
// (https://github.com/hyiger/coreone-indx-klipper). Rewritten in Rust.

//! What is known of a nozzle that is looked at from the side, and not at its tip.
//!
//! The fan, and filament that goes through, make the tip colder than that place, so the head is told by how much. And if
//! far more has been put into the nozzle than it seems to have got hot by, it does not look at the nozzle: nothing is
//! heated then.

use crate::head::Heat;

/// Whatever filament there is, as nobody says so here: what a metre of it takes to get a degree hotter, J: Prusa's for
/// an unknown one.
const TAKES: f32 = 5.8;
/// Millimetres from where filament ends after it was pulled back, to where it melts: more does not count.
const MOST_BACK: f32 = 27.0;
/// No longer than that between two, in seconds.
const LONGEST: f32 = 2.0;
/// How warm the air is if nothing says so, °C.
const AIR: f32 = 25.0;

const TIP: f32 = 200.0;
const BREAK: f32 = 160.0;
/// How hard heat goes along it, for each millimetre.
const ALONG: f32 = 1.7;
/// Where it is looked at, where its tip and its other end are, and the middle of what gets hot, in millimetres.
const LOOKS: f32 = 11.0;
const TO_TIP: f32 = 28.0 - LOOKS;
const TO_BREAK: f32 = 0.0 - LOOKS;
const TO_MIDDLE: f32 = 11.5 - LOOKS;
const BODY: f32 = 1.17;
const SHARE: f32 = 0.15;
const MOST: f32 = 80.0;

const GETS: f32 = 0.94;
const LOSES: f32 = 30.0;
const FAN: f32 = 145.0;
const WHOLE: f32 = 1.68;
/// It is worked out anew so often, in seconds.
const EVERY: f32 = 0.5;
/// By what it has got it is hotter than this, and so much hotter than it looks: something is wrong.
const HOT: f32 = 200.0;
const TOO_MUCH: f32 = 60.0;

/// So much of the way there, in that time.
fn towards(now: f32, to: f32, seconds: f32, takes: f32) -> f32 {
    let share = 1.0 - libm::expf(-seconds / takes);
    now + (to - now) * share.clamp(0.0, 1.0)
}

/// What is known of it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Nozzle {
    /// When it was looked at last, in microseconds.
    last: Option<u64>,
    /// Filament that has gone since, and how much of that was pulled back, in millimetres.
    pub fed: f32,
    back: f32,
    /// In mm/s, smoothed, and the fan.
    feeds: f32,
    fan: f32,
    /// How hot it has to be, °C, or not known yet, since when, and what it had got by then.
    is: Option<f32>,
    since: f32,
    energy: u32,
    is_cold: bool,
}

impl Nozzle {
    /// By how much its tip is colder than it looks, in hundredths of a degree. Whether something is wrong.
    pub fn looks(&mut self, heat: &Heat, air: Option<f32>) -> (i16, bool) {
        let fed = core::mem::take(&mut self.fed);
        let last = self.last.replace(heat.when);
        let seconds = last.map(|last| heat.when.saturating_sub(last) as f32 * 1e-6);
        let Some(seconds) = seconds.filter(|it| (0.001..LONGEST).contains(it)) else {
            *self = Self {
                last: self.last,
                ..Self::default()
            };
            return (0, false);
        };
        let air = air.unwrap_or(AIR);
        let feeds = (fed - self.back).max(0.0) / seconds;
        self.back = (self.back - fed).clamp(0.0, MOST_BACK);
        self.feeds = towards(self.feeds, feeds, seconds, 1.0);

        let above = heat.looks - air;
        let slope = (self.feeds - 28.0 / TAKES).max(0.0);
        let filament = (above * (-0.12 + slope * 0.0025 * TAKES)).min(0.0);
        let fan = TO_TIP * ALONG / TIP * libm::sqrtf(heat.fan) * above;
        let ends = TO_BREAK * ALONG / BREAK * above;
        let heats = TO_MIDDLE * BODY * ALONG * heat.rate;
        let offset = SHARE * (fan + heats + ends + filament);
        let offset = (offset.clamp(-MOST, MOST) * 100.0) as i16;

        let looks = (heat.looks + heat.nozzle) / 2.0;
        (offset, self.gets(heat, looks, air, seconds))
    }

    /// Whether it has been given far more than it shows.
    fn gets(&mut self, heat: &Heat, looks: f32, air: f32, seconds: f32) -> bool {
        let above = looks - heat.board;
        let Some(is) = self.is else {
            (self.is, self.energy, self.since) = (Some(looks), heat.energy, 0.0);
            (self.fan, self.is_cold) = (heat.fan, false);
            return false;
        };
        let is = match self.is_cold && above > 30.0 {
            true => {
                self.is_cold = false;
                looks
            }
            false => is,
        };
        self.fan = towards(self.fan, heat.fan, seconds, 0.7);
        self.since += seconds;
        if self.since < EVERY {
            self.is = Some(is);
            return false;
        }
        // It wraps round.
        let got = heat.energy.wrapping_sub(self.energy) as f32 * 1e-6;
        let power = got / self.since * GETS;
        let mut loses = 1.0 / LOSES;
        if looks - air > 50.0 {
            // What is around it is as warm as its board.
            loses *= above.max(0.0) / (looks - air);
        }
        loses += libm::sqrtf(self.fan.max(0.0)) / FAN + TAKES * self.feeds * 0.001;
        let is = is + (power - loses * (is - air)) / WHOLE * self.since;
        (self.is, self.energy, self.since) = (Some(is), heat.energy, 0.0);
        self.is_cold |= above < 20.0 && is < 100.0;
        is > HOT && is > looks + TOO_MUCH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One that is heated by so many watts, and looks as hot as `shows` makes of what it is. How long until that is
    /// found wrong, in seconds.
    fn heats(shows: impl Fn(f32) -> f32) -> (Option<f32>, i16) {
        let (mut nozzle, mut temp, mut energy) = (Nozzle::default(), 25.0_f32, 0.0_f64);
        let (mut was, mut offset) = (25.0, 0);
        for i in 1..1200_u64 {
            let power = if temp < 215.0 { 40.0 } else { 6.0 };
            energy += f64::from(power) * 1e5;
            temp += (power * GETS - (temp - 25.0) / LOSES) / WHOLE * 0.1;
            let looks = shows(temp);
            let heat = Heat {
                when: i * 100_000,
                looks,
                nozzle: looks,
                rate: (looks - was) * 10.0,
                board: 25.0,
                fan: 0.0,
                power: 0.5,
                energy: energy as u64 as u32,
            };
            was = looks;
            let wrong;
            (offset, wrong) = nozzle.looks(&heat, Some(25.0));
            if wrong {
                return (Some(i as f32 / 10.0), offset);
            }
        }
        (None, offset)
    }

    #[test]
    fn it_is_noticed_if_it_does_not_show_what_it_got() {
        let (wrong, offset) = heats(|temp| temp);
        assert_eq!(wrong, None);
        // Its cold end takes some of it, so the tip is a little hotter than where it is looked at.
        assert!((-1200..0).contains(&offset), "{offset}");
        let (wrong, _) = heats(|_| 25.0);
        assert!(wrong.is_some_and(|at| at < 15.0), "{wrong:?}");
        let (wrong, _) = heats(|temp| 25.0 + 0.6 * (temp - 25.0));
        assert!(wrong.is_some(), "{wrong:?}");
    }

    #[test]
    fn a_fan_makes_its_tip_colder() {
        let heat = |i: u64, fan| Heat {
            when: i * 100_000,
            looks: 215.0,
            nozzle: 215.0,
            rate: 0.0,
            board: 38.0,
            fan,
            power: 0.0,
            energy: 0,
        };
        let mut nozzle = Nozzle::default();
        nozzle.looks(&heat(1, 0.0), None);
        let (without, _) = nozzle.looks(&heat(2, 0.0), None);
        let (with, _) = nozzle.looks(&heat(3, 1.0), None);
        // 17 mm of 1.7 K/W each, over 200, of 190 °C, and 15 % of that.
        assert!(
            (f32::from(with - without) - 411.0).abs() < 3.0,
            "{with} {without}"
        );
    }
}
