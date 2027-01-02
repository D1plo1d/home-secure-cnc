// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where pulses go: words for a DMA channel, or only the steps, for what makes the pulses itself.

use crate::SLOTS_PER_SAMPLE;

/// What takes the pulses of some samples.
pub trait Out {
    /// What takes those of one.
    type Sample<'a>: Pulses
    where
        Self: 'a;

    /// How many samples there is room for.
    fn samples(&self) -> usize;
    /// One of them, with every pin low.
    fn sample(&mut self, i: usize) -> Self::Sample<'_>;
    /// Nothing happens in what is over behind the last whole sample, with these pins high.
    fn still(&mut self, high: u16);
    /// All pins are low, all the time.
    fn clear(&mut self);
    /// Whether that step pin has any pulse.
    fn steps(&self, pin: u16) -> bool;
}

/// What takes the pulses of one sample, by its slots.
pub trait Pulses {
    /// A direction pin is high, or low, all the time but for [`Self::turn`].
    fn rests(&mut self, pin: u16, high: bool);
    /// A direction pin is high, or low, from this slot on.
    fn turn(&mut self, slot: usize, pin: u16, high: bool);
    /// A step pin is high for this slot, and whether its direction is.
    fn step(&mut self, slot: usize, pin: u16, way: bool);
    /// A laser's pin is high for this slot.
    fn light(&mut self, slot: usize, pin: u16);
}

/// A word for each microsecond, whose bits are the pins.
impl Out for [u16] {
    type Sample<'a> = &'a mut [u16; SLOTS_PER_SAMPLE];

    fn samples(&self) -> usize {
        self.len() / SLOTS_PER_SAMPLE
    }

    fn sample(&mut self, i: usize) -> Self::Sample<'_> {
        let out = &mut self.as_chunks_mut().0[i];
        out.fill(0);
        out
    }

    fn still(&mut self, high: u16) {
        self.as_chunks_mut::<SLOTS_PER_SAMPLE>().1.fill(high);
    }

    fn clear(&mut self) {
        self.fill(0);
    }

    fn steps(&self, pin: u16) -> bool {
        self.iter().any(|word| word & pin != 0)
    }
}

/// The same for as many as are known.
impl<const N: usize> Out for [u16; N] {
    type Sample<'a> = &'a mut [u16; SLOTS_PER_SAMPLE];

    fn samples(&self) -> usize {
        self[..].samples()
    }

    fn sample(&mut self, i: usize) -> Self::Sample<'_> {
        self[..].sample(i)
    }

    fn still(&mut self, high: u16) {
        self[..].still(high);
    }

    fn clear(&mut self) {
        self.fill(0);
    }

    fn steps(&self, pin: u16) -> bool {
        self[..].steps(pin)
    }
}

impl Pulses for &mut [u16; SLOTS_PER_SAMPLE] {
    fn rests(&mut self, pin: u16, high: bool) {
        if high {
            self.iter_mut().for_each(|word| *word |= pin);
        }
    }

    fn turn(&mut self, slot: usize, pin: u16, high: bool) {
        for word in &mut self[slot..] {
            match high {
                true => *word |= pin,
                false => *word &= !pin,
            }
        }
    }

    fn step(&mut self, slot: usize, pin: u16, _: bool) {
        self[slot] |= pin;
    }

    fn light(&mut self, slot: usize, pin: u16) {
        self[slot] |= pin;
    }
}

/// Only the steps, of up to ten samples, with room for `N`: for a machine whose motors are all
/// driven by something that is told when to make each. The step pin of a line has to be the lower of two that are next
/// to each other, and the direction the other, as `hs-cnc` has them. There is no laser here.
#[derive(Clone, Debug)]
pub struct Sparse<const N: usize> {
    /// Microseconds from the beginning, the line, and the direction's pin. Those of each line are in their order.
    steps: [u16; N],
    len: usize,
    samples: usize,
}

/// Bits of a step for when it is, and for its line; and that for its direction.
const SLOT_BITS: u32 = 10;
const LINE_BITS: u32 = 3;
const WAY: u16 = 1 << (SLOT_BITS + LINE_BITS);

impl<const N: usize> Sparse<N> {
    /// For so many samples.
    pub const fn new(samples: usize) -> Self {
        assert!(samples * SLOTS_PER_SAMPLE <= 1 << SLOT_BITS);
        Self {
            steps: [0; N],
            len: 0,
            samples,
        }
    }

    /// What was rendered last.
    pub fn made(&self) -> Made<'_> {
        Made {
            steps: &self.steps[..self.len.min(N)],
            slots: self.samples * SLOTS_PER_SAMPLE,
            is_whole: self.len <= N,
        }
    }
}

impl<const N: usize> Out for Sparse<N> {
    type Sample<'a> = One<'a>;

    fn samples(&self) -> usize {
        self.samples
    }

    fn sample(&mut self, i: usize) -> Self::Sample<'_> {
        if i == 0 {
            self.len = 0;
        }
        One {
            from: (i * SLOTS_PER_SAMPLE) as u16,
            steps: &mut self.steps,
            len: &mut self.len,
        }
    }

    fn still(&mut self, _: u16) {}

    fn clear(&mut self) {
        self.len = 0;
    }

    fn steps(&self, pin: u16) -> bool {
        self.made()
            .of(pin.trailing_zeros() as u8 / 2)
            .next()
            .is_some()
    }
}

/// One sample of a [`Sparse`].
#[derive(Debug)]
pub struct One<'a> {
    from: u16,
    steps: &'a mut [u16],
    len: &'a mut usize,
}

impl Pulses for One<'_> {
    fn rests(&mut self, _: u16, _: bool) {}

    fn turn(&mut self, _: usize, _: u16, _: bool) {}

    fn step(&mut self, slot: usize, pin: u16, way: bool) {
        // What there is no room for is missed by `Made::is_whole`.
        if let Some(step) = self.steps.get_mut(*self.len) {
            let line = pin.trailing_zeros() as u16 / 2;
            *step = (self.from + slot as u16) | line << SLOT_BITS | if way { WAY } else { 0 };
        }
        *self.len += 1;
    }

    fn light(&mut self, _: usize, _: u16) {}
}

/// The steps that a [`Sparse`] has.
#[derive(Clone, Copy, Debug)]
pub struct Made<'a> {
    steps: &'a [u16],
    /// Microseconds that they are of.
    pub slots: usize,
    /// There was room for all of them. If not the machine has to stop, as its motors will not be where they should.
    pub is_whole: bool,
}

impl<'a> Made<'a> {
    /// Whether there is any.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Those of a line, as they come: the microsecond, and whether the direction's pin is high.
    pub fn of(&self, line: u8) -> impl Iterator<Item = (usize, bool)> + use<'a> {
        const LINE: u16 = ((1 << LINE_BITS) - 1) << SLOT_BITS;
        let all = self.steps.iter();
        all.filter(move |step| **step & LINE == u16::from(line) << SLOT_BITS)
            .map(|step| (usize::from(step & ((1 << SLOT_BITS) - 1)), step & WAY != 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// Only the steps are the same steps.
    #[test]
    fn the_steps_are_those_of_the_words() {
        use crate::stepper::Stepper;
        let config = |line: u8, reversed| crate::StepperConfig {
            steps_per_mm: 320.0,
            step_bit: 2 * line,
            dir_bit: 2 * line + 1,
            reversed,
        };
        let new = |line, reversed| Stepper::new(&config(line, reversed)).unwrap();
        let mut one = [new(0, false), new(1, true), new(7, false)];
        let mut two = one.clone();
        let (mut words, mut sparse) = ([0u16; 1000], Sparse::<4000>::new(10));
        let (mut at, mut seed) = ([0i64; 3], 9u32);
        for _ in 0..2000 {
            for i in 0..10 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let by = i64::from(seed >> 15) - (1 << 16);
                at = [at[0] + by, at[1] - by / 7, at[2] + by / 300];
                for (k, at) in at.into_iter().enumerate() {
                    if k == 0 {
                        let _ = words.sample(i);
                    }
                    let mut out = &mut words.as_chunks_mut().0[i];
                    one[k].follow(at, &mut out);
                    two[k].follow(at, &mut sparse.sample_on(i, k == 0));
                }
            }
            let made = sparse.made();
            assert!(made.is_whole);
            for line in [0u8, 1, 7] {
                let [step, dir] = [1u16 << (2 * line), 2 << (2 * line)];
                let all = words.iter().enumerate();
                let all = all.filter(|(_, word)| **word & step != 0);
                let all: Vec<_> = all.map(|(at, word)| (at, word & dir != 0)).collect();
                assert_eq!(all, made.of(line).collect::<Vec<_>>());
                assert_eq!(words.steps(step), sparse.steps(step));
            }
        }
    }

    impl<const N: usize> Sparse<N> {
        fn sample_on(&mut self, i: usize, is_first: bool) -> One<'_> {
            let had = self.len;
            let out = self.sample(i);
            if !is_first {
                *out.len = had;
            }
            out
        }
    }
}
