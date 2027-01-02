// SPDX-License-Identifier: AGPL-3.0-or-later

//! A `printer.cfg` as Klipper reads it, with values of more than one line.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::number;
use crate::value::Value;

/// A section with its settings, in the order in which they came. There are hundreds, so they stay in
/// the text that they were read from, and this has where.
#[derive(Clone, Debug)]
pub(crate) struct Section {
    pub(crate) name: String,
    text: Arc<str>,
    /// But for the `gcode` of a macro, which is long.
    all: Vec<Setting>,
    /// Values of several lines.
    long: Vec<String>,
    /// Where that `gcode` is.
    pub(crate) gcode: Option<Lines>,
}

/// A setting: where its key is, and its value.
#[derive(Clone, Copy, Debug)]
struct Setting {
    key: u32,
    key_len: u8,
    value: u32,
    /// [`LONG`] if it is not in one piece there, and `value` its place in [`Section::long`].
    value_len: u16,
}

const LONG: u16 = u16::MAX;

/// Where a setting of several lines is in the text, from behind its `:` to its last line.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lines {
    from: u32,
    to: u32,
}

impl Lines {
    fn lines(self, text: &str) -> core::str::Lines<'_> {
        let text = text.get(self.from as usize..self.to as usize);
        text.unwrap_or_default().trim_end().lines()
    }

    /// The setting, as [`Section::get`] would have it.
    pub(crate) fn of(self, text: &str) -> String {
        let mut lines = self.lines(text);
        let mut out = String::from(bare(lines.next().unwrap_or_default()).trim());
        for line in lines {
            out.push('\n');
            out.push_str(bare(line).trim());
        }
        out.truncate(out.trim_end().len());
        out
    }
}

impl Section {
    fn key(&self, setting: &Setting) -> &str {
        let from = setting.key as usize;
        &self.text[from..from + usize::from(setting.key_len)]
    }

    fn value(&self, setting: &Setting) -> &str {
        let from = setting.value as usize;
        match setting.value_len {
            LONG => &self.long[from],
            len => &self.text[from..from + usize::from(len)],
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        let mut all = self.all.iter();
        let found = all.find(|it| self.key(it).eq_ignore_ascii_case(key));
        found.map(|it| self.value(it))
    }

    /// All of them, by their keys in small letters.
    pub(crate) fn all(&self) -> impl Iterator<Item = (String, &str)> {
        let all = self.all.iter();
        all.map(|it| (self.key(it).to_lowercase(), self.value(it)))
    }

    /// Puts one in, in place of one with the same key: the last one counts.
    fn put(&mut self, text: &str, (key_at, key): (u32, &str), value: Lines) {
        let is_same = |it: &Setting| {
            let from = it.key as usize;
            text[from..from + usize::from(it.key_len)].eq_ignore_ascii_case(key)
        };
        self.all.retain(|it| !is_same(it));
        let is_macro = self.name.starts_with("gcode_macro ") || self.name == "homing_override";
        if is_macro && key.eq_ignore_ascii_case("gcode") {
            self.gcode = Some(value);
            return;
        }
        let Ok(key_len) = u8::try_from(key.len()) else {
            return;
        };
        let first = bare(value.lines(text).next().unwrap_or_default()).trim();
        let whole = value.of(text);
        let (at, value_len) = match u16::try_from(first.len()) {
            // What follows may only have been said about it.
            Ok(len) if len < LONG && whole == first => (place(text, first), len),
            _ => {
                self.long.push(whole);
                (self.long.len() as u32 - 1, LONG)
            }
        };
        self.all.push(Setting {
            key: key_at,
            key_len,
            value: at,
            value_len,
        });
    }
}

/// Where a piece of the text begins.
fn place(text: &str, piece: &str) -> u32 {
    (piece.as_ptr() as usize - text.as_ptr() as usize) as u32
}

/// A line without what is said behind `#`, or behind `;` after a space.
fn bare(line: &str) -> &str {
    let line = line.split('#').next().unwrap_or("");
    let mut before = ' ';
    for (at, c) in line.char_indices() {
        if c == ';' && before.is_whitespace() {
            return &line[..at];
        }
        before = c;
    }
    line
}

pub(crate) fn read(whole: &Arc<str>) -> Vec<Section> {
    let text = &**whole;
    let mut sections: Vec<Section> = Vec::new();
    let mut at: Option<usize> = None;
    // The setting whose value may go on, and how far in it began.
    let mut open: Option<((u32, &str), Lines, usize)> = None;
    for line in text.split_inclusive('\n') {
        let begins = place(text, line);
        let to = begins + line.len() as u32;
        let line = bare(line);
        let body = line.trim();
        let indent = line.len() - line.trim_start().len();
        if let Some((_, value, begun)) = &mut open
            && (body.is_empty() || indent > *begun)
        {
            value.to = to;
            continue;
        }
        if body.is_empty() {
            continue;
        }
        if let (Some((key, value, _)), Some(at)) = (open.take(), at) {
            sections[at].put(text, key, value);
        }
        if let Some((name, _)) = body.strip_prefix('[').and_then(|b| b.split_once(']')) {
            let same = sections.iter().position(|section| section.name == name);
            at = Some(same.unwrap_or_else(|| {
                sections.push(Section {
                    name: name.into(),
                    text: whole.clone(),
                    all: Vec::new(),
                    long: Vec::new(),
                    gcode: None,
                });
                sections.len() - 1
            }));
        } else if let Some((key, value)) = body.split_once(['=', ':']) {
            let from = place(text, value);
            let key = key.trim();
            open = Some(((place(text, key), key), Lines { from, to }, indent));
        }
    }
    if let (Some((key, value, _)), Some(at)) = (open, at) {
        sections[at].put(text, key, value);
    }
    for section in &mut sections {
        section.all.shrink_to_fit();
    }
    sections.shrink_to_fit();
    sections
}

/// What Klipper would make of a setting. It knows of each what it should be, and here that is
/// told from how it looks: these are whole numbers, and any others have a fraction.
pub(crate) fn typed(key: &str, value: &str) -> Value {
    const WHOLE: [&str; 6] = [
        "microsteps",
        "full_steps_per_rotation",
        "samples",
        "samples_tolerance_retries",
        "round_probe_count",
        "probe_count",
    ];
    let one = |value: &str| match (number::read_int(value, 10), number::read_float(value)) {
        (Some(value), _) if WHOLE.contains(&key) => Some(Value::Int(value)),
        (_, Some(value)) => Some(Value::Float(value)),
        _ => None,
    };
    match value.to_lowercase().as_str() {
        "true" | "yes" | "on" => return Value::Bool(true),
        "false" | "no" | "off" => return Value::Bool(false),
        _ => {}
    }
    if let Some(value) = one(value) {
        return value;
    }
    let several: Option<Vec<Value>> = value.split(',').map(|value| one(value.trim())).collect();
    match several {
        Some(several) if several.len() > 1 => Value::Tuple(several.into()),
        _ => Value::text(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_values_of_several_lines() {
        let text = "[printer]\nmax_accel: 3000 ; not much\n[gcode_macro A]\nvariable_X = 1 # one\ngcode:\n    \
             {% if x %} # so\n\n      G1 X1;fast\n    {% endif %}\nrename_existing: B\n[printer]\nmax_accel: 5000\n";
        let all = read(&text.into());
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].get("max_accel"), Some("5000"));
        assert_eq!(all[1].get("variable_x"), Some("1"));
        assert_eq!(
            all[1].gcode.map(|lines| lines.of(text)).as_deref(),
            Some("\n{% if x %}\n\nG1 X1;fast\n{% endif %}")
        );
        assert_eq!(all[1].get("rename_existing"), Some("B"));
    }
}
