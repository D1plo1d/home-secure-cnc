// SPDX-License-Identifier: AGPL-3.0-or-later

//! Works out templates for `tools/klipper/templates.py`: a dictionary and a template at a
//! time, each after its length and the end of a line. The answers come as `ok` or `no`, a
//! length, the end of the line, and what came out or what is wrong.

use std::io::{BufRead, Write};

fn piece(from: &mut impl BufRead) -> Option<String> {
    let mut line = String::new();
    from.read_line(&mut line).ok().filter(|len| *len > 0)?;
    let mut bytes = vec![0; line.trim().parse().ok()?];
    from.read_exact(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

fn main() {
    let mut from = std::io::stdin().lock();
    let mut to = std::io::stdout().lock();
    while let (Some(names), Some(template)) = (piece(&mut from), piece(&mut from)) {
        let (how, text) = match hs_macro::render(&template, &names) {
            Ok(text) => ("ok", text),
            Err(why) => ("no", why.0),
        };
        let done = write!(to, "{how} {}\n{text}", text.len()).and_then(|()| to.flush());
        if done.is_err() {
            return;
        }
    }
}
