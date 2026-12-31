// SPDX-License-Identifier: AGPL-3.0-or-later

use super::*;
use std::vec::Vec;

/// A motor that is uneven, what hangs on its belt, and an accelerometer on that.
struct Machine {
    /// How much each wave is off, and from where on, forwards and backwards.
    uneven: [[[f64; 2]; 4]; 2],
    /// How often it rings, how soon that dies down, and how much noise there is.
    rings: f64,
    damps: f64,
    noise: f64,
    /// How often in a second it listens.
    hertz: f64,
    seed: u32,
}

impl Machine {
    fn random(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        f64::from(self.seed) / f64::from(u32::MAX) - 0.5
    }

    /// What is heard of a pass, if it is listened a little too early or too late.
    fn goes(&mut self, pass: &Pass, tune: &Tune, late: f64) -> Vec<[i16; 3]> {
        use std::f64::consts::TAU;
        let way = usize::from(pass.back);
        let sign = if pass.back { -1.0 } else { 1.0 };
        let speed = f64::from(pass.speed / tune.round);
        let round = |value: f32| f64::from(value.round());
        let step = 1.0 / 40_000.0;
        let (mut x, mut v) = (0.0, 0.0);
        let mut out = Vec::new();
        let ring = TAU * self.rings;
        let settles = 0.2;
        let mut next = settles;
        let mut time = 0.0;
        while time < settles + f64::from(pass.seconds) {
            let angle = TAU * speed * time * sign;
            let uneven: f64 = (0..4)
                .map(|h| {
                    let [much, from] = self.uneven[way][h];
                    much / 1024.0 * ((h + 1) as f64 * angle + TAU * from / 1024.0).sin()
                })
                .sum();
            let evens: f64 = (0..4)
                .map(|h| {
                    let [much, from] = pass.evens[way][h];
                    let (mut much, mut from) = (round(much), f64::from(from));
                    if pass.wave == h as u8 + 1 {
                        let share =
                            ((time - settles - late) / f64::from(pass.seconds)).clamp(0.0, 1.0);
                        let [a, b] = [pass.from, pass.to].map(|w| w.map(round));
                        much = a[0] + ((b[0] - a[0]) * share).trunc();
                        from = a[1] + ((b[1] - a[1]) * share).trunc();
                    }
                    much / 1024.0 * ((h + 1) as f64 * angle + TAU * from / 1024.0).sin()
                })
                .sum();
            // In millimetres.
            let off = (uneven + evens) * f64::from(tune.round);
            let pull = ring * ring * (off - x) - 2.0 * self.damps * ring * v;
            v += pull * step;
            x += v * step;
            if time >= next {
                next += 1.0 / self.hertz;
                // It sits askew, and there is what it weighs. A thousandth of g is about one step.
                let says = [0.6, -0.5, 0.62].map(|part| part * pull / 9.81 / 4.0 * 16.0);
                let noise = [0; 3].map(|_| self.random() * self.noise);
                out.push([0, 1, 2].map(|i| (says[i] + noise[i] + [10.0, -20.0, 4000.0][i]) as i16));
            }
            time += step;
        }
        out
    }

    fn calibrates(&mut self, tune: Tune, late: f64) -> (Option<Passed>, usize, f32) {
        let mut evener = Evener::default();
        let mut pass = Pass::first(0, &tune);
        let (mut count, mut long) = (0, 0.0);
        loop {
            count += 1;
            long += pass.seconds;
            assert!(count < 400 && pass.speed * long < 1e9);
            evener.begins(pass, tune);
            for sample in self.goes(&pass, &tune, late) {
                evener.hears(Some(sample));
            }
            match evener.ends() {
                Some(Passed::Next(next)) => pass = next,
                other => return (other, count, long),
            }
        }
    }
}

const TUNE: Tune = Tune {
    round: 0.32,
    speeds: [6.4, 128.0],
};

fn machine() -> Machine {
    Machine {
        uneven: [
            [[2.0, 100.0], [9.0, 300.0], [0.0; 2], [3.0, 700.0]],
            [[2.0, 100.0], [6.0, 900.0], [0.0; 2], [4.0, 150.0]],
        ],
        rings: 210.0,
        damps: 0.08,
        noise: 40.0,
        hertz: 1587.0,
        seed: 7,
    }
}

/// What it was given is what it finds, the other way round.
#[test]
fn it_finds_what_a_motor_is_off_by() {
    for (rings, late) in [(210.0, 0.0), (330.0, 0.01), (130.0, -0.01)] {
        let mut machine = Machine { rings, ..machine() };
        let (found, count, long) = machine.calibrates(TUNE, late);
        let Some(Passed::Evens(evens, left)) = found else {
            panic!("{found:?}");
        };
        std::println!("{rings} Hz: {count} passes, {long:.0} s, {evens:?} {left:?}");
        for way in 0..2 {
            for wave in [1, 3] {
                let [much, from] = evens[way][wave];
                let [is, at] = machine.uneven[way][wave];
                assert!((f64::from(much) - is).abs() <= 1.0, "{way} {wave}: {much}");
                let off = (f64::from(from) - at - 512.0 + 512.0).rem_euclid(1024.0) - 512.0;
                assert!(off.abs() < 40.0, "{way} {wave}: {from}");
            }
            assert!(left[way] < 0.4, "{left:?}");
        }
    }
}

/// An even one is left as it is.
#[test]
fn it_does_nothing_to_an_even_motor() {
    let mut machine = Machine {
        uneven: [[[0.0; 2]; 4]; 2],
        ..machine()
    };
    let (found, ..) = machine.calibrates(TUNE, 0.0);
    assert_eq!(found, Some(Passed::Useless));
}

/// What was heard with gaps in it is heard again, and nothing at all is no reason to go on for ever.
#[test]
fn it_gives_up_if_nobody_says_anything() {
    let mut evener = Evener::default();
    let mut pass = Pass::first(1, &TUNE);
    for i in 0..=AGAIN {
        evener.begins(pass, TUNE);
        (0..500).for_each(|_| evener.hears(Some([1, 2, 3])));
        evener.hears(None);
        match evener.ends() {
            Some(Passed::Next(next)) => {
                assert!(i < AGAIN && next.no != pass.no && next.speed == pass.speed);
                pass = next;
            }
            other => assert!(i == AGAIN && other.is_none()),
        }
    }
}
