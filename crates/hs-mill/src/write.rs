// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Kind, Place, Plan, Stock, Tool, Way};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// The G-code, and what there is to say of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    /// The G-code.
    pub text: String,
    /// How long it takes, about, without what people do in between.
    pub seconds: f64,
}

/// To a thousandth, without what says nothing.
fn number(v: f64) -> String {
    let n = libm::round(v * 1000.0) as i64;
    let sign = if n < 0 { "-" } else { "" };
    let (whole, part) = (n.unsigned_abs() / 1000, n.unsigned_abs() % 1000);
    if part == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{part:03}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

/// What may stand in a comment without meaning anything there.
fn plain(text: &str) -> String {
    let safe = |c: char| match c {
        '=' | ':' | ';' => ' ',
        c if c.is_control() => ' ',
        c => c,
    };
    text.chars().map(safe).take(120).collect::<String>()
}

/// What a person calls a tool.
fn called(tool: &Tool) -> String {
    let wide = number(tool.width);
    match tool.kind {
        Kind::Flat => format!("end mill, {wide} mm"),
        Kind::Ball => format!("ball nose, {wide} mm"),
        Kind::Vee => format!("V-bit, {}°", number(tool.angle)),
    }
}

/// How fast it goes through the air, in millimetres a second: a guess, for the time.
const FAST: f64 = 40.0;

/// Writes down where the tools go. Zero is at the front left of the stock, on top of it, so that
/// a tool can be touched off there; `parts` says what is in it, and `sheet` what the stock is.
pub fn gcode(name: &str, sheet: &str, plan: &Plan, tools: &[Tool], stock: &Stock) -> Made {
    let mut out = String::new();
    let mut seconds = 0.0;
    let mut names = Vec::new();
    let up = stock.safe;
    for (n, (t, moves)) in plan.work.iter().enumerate() {
        let tool = &tools[*t];
        names.push(format!("; tool {} = {}\n", n + 1, called(tool)));
        if n > 0 {
            out += &format!("M5\nM6 T{}\n", n + 1);
        }
        out += &format!("G0 Z{}\nM3 S{}\n", number(up), number(tool.turns));
        let mut at: Place = [0.0, 0.0, stock.size[2] + up];
        let (mut feed, mut was) = (0.0, None);
        for m in moves {
            let text = |v: f64| number(v);
            let mut line = String::new();
            let word = if m.way == Way::Fast { "G0" } else { "G1" };
            for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
                let shift = if i == 2 { stock.size[2] } else { 0.0 };
                let (new, old) = (text(m.to[i] - shift), text(at[i] - shift));
                if new != old || was.is_none() && i < 2 {
                    line += &format!(" {axis}{new}");
                }
            }
            let long = (0..3).map(|i| (m.to[i] - at[i]) * (m.to[i] - at[i])).sum();
            let long = libm::sqrt(long);
            at = m.to;
            was = Some(());
            if line.is_empty() {
                continue;
            }
            let speed = match m.way {
                Way::Fast => FAST * 60.0,
                Way::Cut => tool.feed,
                Way::Down => tool.plunge,
            };
            if m.way != Way::Fast && speed != feed {
                line += &format!(" F{}", text(speed));
                feed = speed;
            }
            seconds += long / speed * 60.0 + if m.way == Way::Fast { 0.1 } else { 0.0 };
            out += word;
            out += &line;
            out.push('\n');
        }
    }
    let about = libm::ceil(seconds).to_string();
    let mut text = format!("; for a mill\n;TIME:{about}\n; {}\n", plain(name));
    if !sheet.is_empty() {
        text += &format!("; sheet = {}\n", plain(sheet));
    }
    names.iter().for_each(|name| text += name);
    text += "; zero is at the front left corner, on top\nG21\nG90\n";
    text += &out;
    text += &format!("M5\nG0 Z{}\nG0 X0 Y0\nM2\n", number(up));
    Made { text, seconds }
}
