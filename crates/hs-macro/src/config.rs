// SPDX-License-Identifier: AGPL-3.0-or-later

//! A `printer.cfg` as Klipper reads it, with values of more than one line.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::number;
use crate::value::Value;

/// A section with its settings, in the order in which they came.
#[derive(Clone, Debug)]
pub(crate) struct Section {
    pub(crate) name: String,
    pub(crate) all: Vec<(String, String)>,
}

impl Section {
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        let mut found = self.all.iter().filter(|(k, _)| k == key);
        found.next().map(|(_, value)| &**value)
    }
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

pub(crate) fn read(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    let mut at = None;
    // How far in the setting began whose value may go on.
    let mut open: Option<usize> = None;
    for line in text.lines() {
        let line = bare(line);
        let body = line.trim();
        let indent = line.len() - line.trim_start().len();
        let last = at.and_then(|at: usize| sections[at].all.last_mut());
        if let (Some(begun), Some((_, value))) = (open, last)
            && (body.is_empty() || indent > begun)
        {
            value.push('\n');
            value.push_str(body);
            continue;
        }
        if body.is_empty() {
            continue;
        }
        open = None;
        if let Some((name, _)) = body.strip_prefix('[').and_then(|b| b.split_once(']')) {
            let same = sections.iter().position(|section| section.name == name);
            at = Some(same.unwrap_or_else(|| {
                sections.push(Section {
                    name: name.into(),
                    all: Vec::new(),
                });
                sections.len() - 1
            }));
            continue;
        }
        let Some(section) = at.map(|at| &mut sections[at]) else {
            continue;
        };
        if let Some((key, value)) = body.split_once(['=', ':']) {
            let key = key.trim().to_lowercase();
            // The last one counts.
            section.all.retain(|(k, _)| *k != key);
            section.all.push((key, value.trim().to_string()));
            open = Some(indent);
        }
    }
    for (_, value) in sections.iter_mut().flat_map(|section| &mut section.all) {
        value.truncate(value.trim_end().len());
    }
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
        let all = read(
            "[printer]\nmax_accel: 3000 ; not much\n[gcode_macro A]\nvariable_X = 1 # one\ngcode:\n    \
             {% if x %} # so\n\n      G1 X1;fast\n    {% endif %}\nrename_existing: B\n[printer]\nmax_accel: 5000\n",
        );
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].get("max_accel"), Some("5000"));
        assert_eq!(all[1].get("variable_x"), Some("1"));
        assert_eq!(
            all[1].get("gcode"),
            Some("\n{% if x %}\n\nG1 X1;fast\n{% endif %}")
        );
        assert_eq!(all[1].get("rename_existing"), Some("B"));
    }
}
