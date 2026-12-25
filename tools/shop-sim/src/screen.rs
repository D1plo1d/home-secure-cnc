// SPDX-License-Identifier: AGPL-3.0-or-later

//! The machine's own touch screen, in a browser: the same pixels, sent the same way, a few
//! rows at a time and only those that are other than before. A mouse is the finger.

use hs_screen::{BAND, BAND_BYTES, BANDS, HIGH, Marks, Panel, WIDE};
use hs_shop::{Drive, Files, Shop};
use std::fmt::Write;

/// How often the firmware looks for a finger, in milliseconds, and at the shop.
const LOOKS: u32 = 20;
const DRAWS: u32 = 100;

pub struct Screen {
    panel: Panel,
    /// What the display's own memory has.
    pixels: Vec<u8>,
    marks: Marks,
    /// Rows sent since it was switched on.
    sent: usize,
    finger: Option<(u16, u16)>,
    /// How often a finger still has to be seen before it may leave.
    held: u32,
    leaves: bool,
    looked: u32,
    drew: u32,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            panel: Panel::default(),
            pixels: vec![0; WIDE * HIGH * 2],
            marks: [0; BANDS],
            sent: 0,
            finger: None,
            held: 0,
            leaves: false,
            looked: 0,
            drew: 0,
        }
    }
}

impl Screen {
    pub fn set_up(&mut self, setup: &hs_device::Setup<'_>) {
        hs_shop_device::set_up(&mut self.panel, setup);
    }

    pub fn go_on<F: Files>(&mut self, now: u32, shop: &mut Shop<F>, drives: &mut [&mut dyn Drive]) {
        if now.wrapping_sub(self.looked) < LOOKS {
            return;
        }
        self.looked = now;
        self.panel.touch(now, self.finger, shop, drives);
        self.held = self.held.saturating_sub(1);
        let touched = self.finger.is_some();
        if self.leaves && self.held == 0 {
            (self.finger, self.leaves) = (None, false);
        }
        if !touched && now.wrapping_sub(self.drew) < DRAWS {
            return;
        }
        self.drew = now;
        self.panel.look(now, shop, drives);
        let marks = self.panel.scene().marks();
        for band in (0..BANDS).filter(|band| marks[*band] != self.marks[*band]) {
            let mut bytes = [0; BAND_BYTES];
            self.panel.scene().band(band, &mut bytes);
            self.pixels[band * BAND_BYTES..][..BAND_BYTES].copy_from_slice(&bytes);
            self.sent += BAND;
        }
        self.marks = marks;
    }

    pub fn page(&mut self, path: &str) -> Option<(&'static str, Vec<u8>)> {
        let mut parts = path.split('/');
        match parts.next()? {
            "" => return Some(("text/html", include_bytes!("screen.html").to_vec())),
            "picture" => return Some(("application/octet-stream", self.pixels.clone())),
            "finger" => {
                let mut place = || parts.next()?.parse::<u16>().ok();
                match (place(), place()) {
                    (Some(x), Some(y)) => {
                        (self.finger, self.held, self.leaves) = (Some((x, y)), 2, false);
                    }
                    // However short it was, the chip has seen it.
                    _ => self.leaves = true,
                }
            }
            "words" => {}
            _ => return None,
        }
        // For tests: what it says, and where its buttons are.
        let scene = self.panel.scene();
        let words: Vec<&str> = scene.words().collect();
        let mut json = format!(
            r#"{{"dark":{},"sent":{},"words":{:?},"buttons":["#,
            self.panel.is_dark(),
            self.sent,
            words
        );
        for (i, button) in scene.buttons.iter().enumerate() {
            let comma = if i == 0 { "" } else { "," };
            let (x, y) = button.middle();
            let _ = write!(
                json,
                r#"{comma}{{"label":{:?},"x":{x},"y":{y}}}"#,
                button.label
            );
        }
        json.push_str("]}");
        Some(("application/json", json.into_bytes()))
    }
}
