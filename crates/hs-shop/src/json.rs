// SPDX-License-Identifier: AGPL-3.0-or-later

use alloc::string::String;
use core::fmt::Write;

/// Writes JSON, for web apps to read.
pub(crate) struct Json {
    out: String,
    /// Whether the next thing needs a comma in front.
    comma: bool,
}

impl Json {
    pub(crate) fn new() -> Self {
        Self {
            out: String::new(),
            comma: false,
        }
    }

    pub(crate) fn end(self) -> String {
        self.out
    }

    fn next(&mut self) {
        if self.comma {
            self.out.push(',');
        }
        self.comma = true;
    }

    fn name(&mut self, name: &str) {
        self.next();
        // Names are ours: nothing to escape.
        let _ = write!(self.out, "\"{name}\":");
        self.comma = false;
    }

    /// `{…}`, as a member called `name`, or an element if that is empty.
    pub(crate) fn object(&mut self, name: &str, inside: impl FnOnce(&mut Self)) {
        self.wrap(name, ['{', '}'], inside);
    }

    /// `[…]`.
    pub(crate) fn list(&mut self, name: &str, inside: impl FnOnce(&mut Self)) {
        self.wrap(name, ['[', ']'], inside);
    }

    fn wrap(&mut self, name: &str, [open, close]: [char; 2], inside: impl FnOnce(&mut Self)) {
        self.start(name);
        self.out.push(open);
        self.comma = false;
        inside(self);
        self.out.push(close);
        self.comma = true;
    }

    fn start(&mut self, name: &str) {
        if name.is_empty() {
            self.next();
        } else {
            self.name(name);
        }
    }

    pub(crate) fn number(&mut self, name: &str, value: f32) {
        self.start(name);
        // To a hundredth, and always something JSON has a word for.
        let value = if value.is_finite() { value } else { 0.0 };
        let hundredths = (value * 100.0 + if value < 0.0 { -0.5 } else { 0.5 }) as i64;
        let sign = if hundredths < 0 { "-" } else { "" };
        let (whole, part) = (hundredths.abs() / 100, hundredths.abs() % 100);
        let _ = match part {
            0 => write!(self.out, "{sign}{whole}"),
            _ => write!(self.out, "{sign}{whole}.{part:02}"),
        };
        self.comma = true;
    }

    pub(crate) fn count(&mut self, name: &str, value: u32) {
        self.start(name);
        let _ = write!(self.out, "{value}");
        self.comma = true;
    }

    pub(crate) fn whole(&mut self, name: &str, value: i32) {
        self.start(name);
        let _ = write!(self.out, "{value}");
        self.comma = true;
    }

    pub(crate) fn yes(&mut self, name: &str, value: bool) {
        self.start(name);
        let _ = write!(self.out, "{value}");
        self.comma = true;
    }

    pub(crate) fn text(&mut self, name: &str, value: &str) {
        self.start(name);
        self.out.push('"');
        for c in value.chars() {
            match c {
                '"' | '\\' => {
                    self.out.push('\\');
                    self.out.push(c);
                }
                // `<` too, should this ever end up inside a page.
                c if c < ' ' || c == '<' || c == '\u{2028}' || c == '\u{2029}' => {
                    let _ = write!(self.out, "\\u{:04x}", c as u32);
                }
                c => self.out.push(c),
            }
        }
        self.out.push('"');
        self.comma = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_json() {
        let mut json = Json::new();
        json.object("", |j| {
            j.text("name", "a \"b\"\n<i>");
            j.number("x", -1.254);
            j.number("nan", f32::NAN);
            j.list("list", |j| {
                j.count("", 1);
                j.object("", |j| j.yes("ok", true));
            });
            j.list("none", |_| ());
        });
        assert_eq!(
            json.end(),
            r#"{"name":"a \"b\"\u000a\u003ci>","x":-1.25,"nan":0,"list":[1,{"ok":true}],"none":[]}"#
        );
    }
}
