// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::SAMPLE_HZ;
use core::f32::consts::{PI, SQRT_2};
use libm::{expf, sqrtf};

/// How many impulses a shaper may have.
pub(crate) const IMPULSES: usize = 3;

/// An input shaper: it makes a move in two or three overlapping parts, timed
/// so that the ringing one part starts is cancelled by the next.
///
/// These are the textbook ones (Singer and Seering, 1990, and after). Each
/// needs the frequency the machine rings at along the axis, in hertz, and how
/// quickly it dies down (damping ratio, about 0.1 for a printer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shaper {
    /// Delay in seconds, and share of the move; shares add up to one.
    pub(crate) impulses: [(f32, f32); IMPULSES],
}

impl Shaper {
    /// No shaping.
    pub const NONE: Self = Self {
        impulses: [(0.0, 1.0), (0.0, 0.0), (0.0, 0.0)],
    };

    /// Two parts, half a period apart. The quickest that is easy on the motors;
    /// the frequency has to be known well.
    pub fn zv(hertz: f32, damping: f32) -> Self {
        Self::spaced(hertz, damping, 0.5, [1.0, 1.0, 0.0])
    }

    /// Three parts, three eighths of a period apart. Forgives a little error in
    /// the frequency, for three quarters of a period: a good default.
    pub fn mzv(hertz: f32, damping: f32) -> Self {
        // Turned by 135° each, 1, √2 and 1 add up to nothing.
        Self::spaced(hertz, damping, 0.375, [1.0, SQRT_2, 1.0])
    }

    /// Three parts, half a period apart. Lets 5% of the ringing through at the
    /// frequency given, to let little more through some way either side.
    pub fn ei(hertz: f32, damping: f32) -> Self {
        Self::spaced(hertz, damping, 0.5, [1.05, 2.0 * 0.95, 1.05])
    }

    fn spaced(hertz: f32, damping: f32, periods: f32, parts: [f32; IMPULSES]) -> Self {
        let hertz = hertz.clamp(5.0, 1000.0);
        let damping = damping.clamp(0.0, 0.5);
        let slowed = sqrtf(1.0 - damping * damping);
        let spacing = periods / (hertz * slowed);
        // What is left of the ringing by the next part.
        let left = expf(-2.0 * PI * periods * damping / slowed);
        let parts = [parts[0], parts[1] * left, parts[2] * left * left];
        let sum: f32 = parts.iter().sum();
        Self {
            impulses: [
                (0.0, parts[0] / sum),
                (spacing, parts[1] / sum),
                (2.0 * spacing, parts[2] / sum),
            ],
        }
    }

    /// How late the shaped motion runs on average, in samples.
    pub(crate) fn lag(&self) -> f32 {
        self.impulses
            .iter()
            .map(|(delay, share)| delay * share)
            .sum::<f32>()
            * SAMPLE_HZ as f32
    }
}
