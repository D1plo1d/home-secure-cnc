// SPDX-License-Identifier: AGPL-3.0-or-later

//! The screen that one of Prusa's printers has itself, with its knob: a [`Panel`] that is drawn, and pressed, through the
//! printer's main board.

use crate::font::Size;
use crate::panel::Panel;
use crate::scene::Marks;
use crate::strokes::joined;
use alloc::vec::Vec;
use hs_boards::{Front, Stroke};
use hs_shop::{Drive, Files, Shop};

/// How often it is drawn anew while nobody uses it, in milliseconds.
const DRAWS: u32 = 200;
/// How many bands are drawn at once, as that takes a moment.
const BANDS: usize = 8;

/// What the printer's main board is to draw: how often that had begun by then, and whether there is to be light.
#[derive(Clone, Debug, PartialEq)]
pub struct Draw {
    /// What to draw, in this order.
    pub strokes: Vec<Stroke>,
    /// See [`Front::begun`].
    pub begun: u32,
    /// Whether anybody is to see it.
    pub light: bool,
}

/// The screen on such a printer.
#[derive(Debug)]
pub struct OnFront {
    /// What is on it.
    pub panel: Panel,
    /// How often the board had begun, the knob was turned and pressed when it was looked at last.
    known: Option<Front>,
    /// What each band shows, as far as that is known.
    shown: [Option<u32>; core::mem::size_of::<Marks>() / 4],
    light: bool,
    drew: u32,
}

impl Default for OnFront {
    fn default() -> Self {
        Self {
            panel: Panel::new(Size::Large),
            known: None,
            shown: [None; _],
            light: true,
            drew: 0,
        }
    }
}

impl OnFront {
    /// To be called often: does what somebody has turned and pressed, and says what to draw, if anything.
    pub fn go_on<F: Files>(
        &mut self,
        now: u32,
        front: Front,
        shop: &mut Shop<F>,
        drives: &mut [&mut dyn Drive],
    ) -> Option<Draw> {
        if front.begun == 0 {
            // It is not there yet, or not any more.
            self.known = None;
            return None;
        }
        let known = self.known.replace(front);
        if known.is_none_or(|known| known.begun != front.begun) {
            self.shown = [None; _];
        }
        let known = known.unwrap_or(front);
        let turned = front.turns.wrapping_sub(known.turns);
        let presses = front.presses.wrapping_sub(known.presses);
        let is_used = turned != 0 || presses != 0 || front.finger != known.finger;
        if turned != 0 {
            self.panel.knob(now, turned, false, shop, drives);
            self.panel.look(now, shop, drives);
        }
        // Twice within a moment is one press more than anybody meant.
        if presses != 0 {
            self.panel.knob(now, 0, true, shop, drives);
        }
        if front.finger.is_some() || known.finger.is_some() {
            self.panel.touch(now, front.finger, shop, drives);
        }
        if is_used || now.wrapping_sub(self.drew) >= DRAWS {
            self.drew = now;
            self.panel.look(now, shop, drives);
        }
        let light = !self.panel.is_dark();
        let mut strokes = Vec::new();
        // What is not drawn yet may be another thing by then.
        if front.is_done {
            let scene = self.panel.scene();
            let marks = scene.marks();
            let other = (0..scene.bands()).filter(|band| self.shown[*band] != Some(marks[*band]));
            let other: Vec<_> = other.take(BANDS).collect();
            for band in &other {
                strokes.extend(scene.strokes(*band));
                self.shown[*band] = Some(marks[*band]);
            }
        }
        if strokes.is_empty() && light == self.light {
            return None;
        }
        self.light = light;
        Some(Draw {
            strokes: joined(strokes),
            begun: front.begun,
            light,
        })
    }
}
