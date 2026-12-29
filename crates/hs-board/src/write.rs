// SPDX-License-Identifier: AGPL-3.0-or-later

//! Writes G-code down.

use crate::mill::number;
use crate::{How, Made, Place, Way};
use alloc::format;
use alloc::string::String;

/// What may stand in a comment without meaning anything there.
pub(crate) fn plain(text: &str) -> String {
    let safe = |c: char| match c {
        '=' | ':' | ';' => ' ',
        c if c.is_control() => ' ',
        c => c,
    };
    text.chars().map(safe).take(120).collect()
}

/// How fast a mill goes through the air, in millimetres a second: a guess, for the time.
const FAST: f64 = 40.0;

/// The G-code of a mill, and about how many seconds it takes without what people do in between.
/// `sheet`: what the stock is. `feels`: how many places along X and Y are touched to know how
/// uneven the copper is, before a side is cut.
pub(crate) fn mill(
    name: &str,
    sheet: &str,
    made: &Made,
    how: &How,
    feels: Option<[usize; 2]>,
) -> (String, f64) {
    let (mut out, mut names) = (String::new(), String::new());
    let mut seconds = 0.0;
    let up = number(how.safe);
    for (n, work) in made.work.iter().enumerate() {
        let turned = if work.turned {
            ", after turning the stock over"
        } else {
            ""
        };
        names += &format!("; tool {} = {}{turned}\n", n + 1, work.name);
        if n > 0 {
            out += &format!("M5\nM6 T{}\n", n + 1);
        }
        out += &format!("G0 Z{up}\n");
        let first = n == 0 || work.turned;
        // It may lie a little beside where it was, and what is touched should be on it all the same.
        let mut inside = 3.0;
        if let Some(pins) = how.pins.filter(|pins| work.turned && pins.seen) {
            let marks = pins.places(made.stock).map(|at| at.map(number).join(","));
            let wide = number(pins.width);
            out += &format!(
                "SEE_STOCK MARK1={},{wide} MARK2={},{wide} SAFE={up} FAST={}\n",
                marks[0],
                marks[1],
                number(FAST * 60.0)
            );
            seconds += 6.0;
            inside = 6.0;
        }
        if let (true, Some([across, along])) = (first, feels) {
            let [w, h] = made.stock.map(|long| number(long - inside));
            out += &format!(
                "BED_MESH_CALIBRATE MESH_MIN={inside},{inside} MESH_MAX={w},{h} PROBE_COUNT={across},{along}\n",
            );
        }
        out += &format!("M3 S{}\n", number(work.turns));
        let mut at: Option<Place> = None;
        let mut feed = 0.0;
        for m in &work.moves {
            let mut line = String::new();
            for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                let new = number(m.to[i]);
                let same = match at {
                    Some(at) => number(at[i]) == new,
                    None => i == 2 && new == up,
                };
                if !same {
                    line += &format!(" {axis}{new}");
                }
            }
            let long: f64 = at.map_or(0.0, |at| {
                libm::sqrt((0..3).map(|i| (m.to[i] - at[i]) * (m.to[i] - at[i])).sum())
            });
            at = Some(m.to);
            if line.is_empty() {
                continue;
            }
            let speed = match m.way {
                Way::Fast => FAST * 60.0,
                Way::Cut => work.feed[0],
                Way::Down => work.feed[1],
            };
            seconds += long / speed * 60.0 + if m.way == Way::Fast { 0.1 } else { 0.0 };
            out += if m.way == Way::Fast { "G0" } else { "G1" };
            out += &line;
            if m.way != Way::Fast && speed != feed {
                out += &format!(" F{}", number(speed));
                feed = speed;
            }
            out.push('\n');
        }
    }
    let mut text = format!(
        "; for a mill\n;TIME:{}\n; {}\n",
        libm::ceil(seconds),
        plain(name)
    );
    if !sheet.is_empty() {
        text += &format!("; sheet = {}\n", plain(sheet));
    }
    text += &names;
    text += "; zero is at the front left corner, on top\nG21\nG90\n";
    text += &out;
    text += &format!("M5\nG0 Z{up}\nG0 X0 Y0\nM2\n");
    (text, seconds)
}
