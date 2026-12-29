// SPDX-License-Identifier: AGPL-3.0-or-later

//! What lies on the table of the first machine if `SHOP_TABLE` says how low
//! that gets, and the two cameras that look
//! at it: one up at the needle, and one down beside it. On the control port:
//!
//! - `/table`: where everything really is, as JSON.
//! - `/table/clear`: nothing is there any more.
//! - `/table/flat/x,y,wide,deep,turn,bright`: a board, a tape or a pad under what was there before. With
//!   a depth of 0 it is round: a mark or a hole.
//! - `/table/part/x,y,top,long,wide,turn,thick,mark,hangs`: something that the needle can take. With a
//!   `mark` it is white paper with a dark round mark so wide on it. If `hangs`, it is on the needle, so
//!   far beside its middle.
//! - `/eye/up.jpg` and `/eye/down.jpg`: what the cameras see.

use image::RgbImage;
use motion_sim::jig::{Flat, Is, Jig, Lens, Part};
use motion_sim::machine::Machine;

pub struct Table {
    jig: Jig,
    up: Lens,
    down: Lens,
}

impl Table {
    /// `down`: the lowest that the needle gets, in the machine's own count. The table is 5 mm higher.
    pub fn new(down: f64) -> Self {
        let up = Lens {
            up: true,
            at: [241.3, 60.8],
            sharp: down + 21.0,
            scale: 38.0,
            turn: 91.4,
            bent: 0.003,
            size: [800, 600],
            noise: 3.0,
        };
        Self {
            jig: Jig {
                round: [0.05, -0.03],
                lowest: down + 5.0,
                ..Jig::default()
            },
            up,
            down: Lens {
                up: false,
                at: [31.7, -12.4],
                sharp: 14.0,
                scale: 27.0,
                turn: -2.2,
                ..up
            },
        }
    }

    pub fn watch(&mut self, machine: &Machine) {
        let vacuum = machine.outputs.slots.iter().any(|slot| slot.share > 0.5);
        self.jig.tick(machine.position(), vacuum);
    }

    /// What one of the cameras sees. The other one is no use to it.
    pub fn look(&mut self, up: bool, at: [f64; 4]) -> RgbImage {
        let lens = if up { self.up } else { self.down };
        let grey = self.jig.look(&lens, at);
        let dots = grey.into_iter().flat_map(|v| [v; 3]).collect();
        let [w, h] = lens.size.map(|n| n as u32);
        RgbImage::from_raw(w, h, dots).expect("as many as that takes")
    }

    pub fn page(&mut self, path: &str) -> Option<String> {
        let mut parts = path.trim_matches('/').split('/');
        let what = parts.next().unwrap_or("");
        let said = parts.next().unwrap_or("").split(',');
        let said: Vec<f64> = said.filter_map(|v| v.parse().ok()).collect();
        match (what, &said[..]) {
            ("", _) => {}
            ("clear", _) => {
                self.jig.flats.clear();
                self.jig.parts.clear();
            }
            ("flat", &[x, y, wide, deep, turn, bright]) => self.jig.flats.push(Flat {
                at: [x, y],
                size: [wide, deep],
                turn,
                bright,
            }),
            ("part", &[x, y, top, long, wide, turn, thick, mark, hangs]) => {
                self.jig.parts.push(Part {
                    is: if hangs == 0.0 { Is::Lying } else { Is::Hanging },
                    at: [x, y],
                    turn,
                    top,
                    size: [long, wide],
                    thick,
                    mark,
                    put: 0,
                });
            }
            _ => return None,
        }
        let part = |part: &Part| {
            let [x, y] = part.at;
            format!(
                r#"{{"is":"{:?}","at":[{x},{y}],"top":{},"turn":{},"size":[{},{}],"put":{}}}"#,
                part.is, part.top, part.turn, part.size[0], part.size[1], part.put
            )
        };
        let parts: Vec<String> = self.jig.parts.iter().map(part).collect();
        Some(format!(r#"{{"parts":[{}]}}"#, parts.join(",")))
    }
}
