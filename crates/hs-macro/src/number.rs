// SPDX-License-Identifier: AGPL-3.0-or-later

//! Numbers as Python writes and reads them.

use alloc::format;
use alloc::string::{String, ToString};

/// A number with a fraction, as short as it can be and still be the same.
pub(crate) fn float(value: f64) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.into();
    }
    let short = format!("{value:e}");
    let (digits, power) = short.split_once('e').unwrap_or((&short, "0"));
    let power: i32 = power.parse().unwrap_or(0);
    if (-4..16).contains(&power) {
        let plain = format!("{value}");
        return match plain.contains('.') {
            true => plain,
            false => plain + ".0",
        };
    }
    exponent(digits, power)
}

fn exponent(digits: &str, power: i32) -> String {
    let sign = if power < 0 { '-' } else { '+' };
    format!("{digits}e{sign}{:02}", power.abs())
}

/// `%e`, with so many digits behind the point.
fn scientific(value: f64, digits: usize) -> String {
    let long = format!("{value:.digits$e}");
    let (digits, power) = long.split_once('e').unwrap_or((&long, "0"));
    exponent(digits, power.parse().unwrap_or(0))
}

/// `%g`, with so many digits in all.
fn general(value: f64, digits: usize, keep: bool) -> String {
    let digits = digits.max(1);
    let long = format!("{value:.*e}", digits - 1);
    let power: i32 = long
        .split_once('e')
        .and_then(|(_, power)| power.parse().ok())
        .unwrap_or(0);
    let tidy = |text: String| match text.contains('.') && !keep {
        true => text.trim_end_matches('0').trim_end_matches('.').to_string(),
        false => text,
    };
    if (-4..digits as i32).contains(&power) {
        return tidy(format!("{value:.*}", (digits as i32 - 1 - power) as usize));
    }
    let (mantissa, _) = long.split_once('e').unwrap_or((&long, ""));
    exponent(&tidy(mantissa.into()), power)
}

/// How a number is to be written: `[[fill]align][sign][#][0][width][,][.digits][type]`, as
/// `str.format` has it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Spec {
    pub(crate) fill: Option<char>,
    pub(crate) align: Option<char>,
    pub(crate) sign: Option<char>,
    pub(crate) keep: bool,
    pub(crate) width: usize,
    pub(crate) comma: Option<char>,
    pub(crate) digits: Option<usize>,
    pub(crate) kind: Option<char>,
}

/// The widest thing that is written.
const WIDEST: usize = 500;

impl Spec {
    pub(crate) fn read(text: &str) -> Option<Self> {
        let mut spec = Self::default();
        let mut rest = text.chars().peekable();
        let is_align = |c: char| matches!(c, '<' | '>' | '=' | '^');
        let mut two = text.chars();
        if let (Some(fill), Some(align)) = (two.next(), two.next())
            && is_align(align)
        {
            (spec.fill, spec.align) = (Some(fill), Some(align));
            rest.by_ref().take(2).for_each(drop);
        } else if let Some(align) = rest.next_if(|c| is_align(*c)) {
            spec.align = Some(align);
        }
        spec.sign = rest.next_if(|c| matches!(c, '+' | '-' | ' '));
        spec.keep = rest.next_if_eq(&'#').is_some();
        if rest.next_if_eq(&'0').is_some() && spec.align.is_none() {
            (spec.fill, spec.align) = (Some('0'), Some('='));
        }
        let number = |rest: &mut core::iter::Peekable<core::str::Chars<'_>>| {
            let mut value = None;
            while let Some(digit) = rest.peek().and_then(|c| c.to_digit(10)) {
                rest.next();
                value = Some((value.unwrap_or(0) * 10 + digit as usize).min(WIDEST + 1));
            }
            value
        };
        spec.width = number(&mut rest).unwrap_or(0);
        spec.comma = rest.next_if(|c| matches!(c, ',' | '_'));
        if rest.next_if_eq(&'.').is_some() {
            spec.digits = Some(number(&mut rest)?);
        }
        spec.kind = rest.next();
        let sound = spec.width <= WIDEST && spec.digits.unwrap_or(0) <= WIDEST;
        (rest.next().is_none() && sound).then_some(spec)
    }

    /// Puts what a number comes to between what it needs to be as wide as it should be.
    fn pad(&self, sign: &str, body: String, right: bool) -> String {
        let body = match self.comma {
            Some(comma) => grouped(&body, comma),
            None => body,
        };
        let short = self
            .width
            .saturating_sub(sign.chars().count() + body.chars().count());
        let fill = |count: usize| -> String {
            core::iter::repeat_n(self.fill.unwrap_or(' '), count).collect()
        };
        match self.align.unwrap_or(if right { '>' } else { '<' }) {
            '<' => format!("{sign}{body}{}", fill(short)),
            '^' => format!("{}{sign}{body}{}", fill(short / 2), fill(short - short / 2)),
            '=' => format!("{sign}{}{body}", fill(short)),
            _ => format!("{}{sign}{body}", fill(short)),
        }
    }

    fn sign(&self, negative: bool) -> &'static str {
        match (negative, self.sign) {
            (true, _) => "-",
            (false, Some('+')) => "+",
            (false, Some(' ')) => " ",
            _ => "",
        }
    }

    pub(crate) fn text(&self, text: &str) -> Option<String> {
        if !matches!(self.kind, None | Some('s')) || self.sign.is_some() || self.align == Some('=')
        {
            return None;
        }
        let cut = text.chars().take(self.digits.unwrap_or(usize::MAX));
        Some(self.pad("", cut.collect(), false))
    }

    pub(crate) fn int(&self, value: i64) -> Option<String> {
        let size = value.unsigned_abs();
        let body = match self.kind {
            None | Some('d' | 'i' | 'u' | 'n') => size.to_string(),
            Some('x') => format!("{size:x}"),
            Some('X') => format!("{size:X}"),
            Some('o') => format!("{size:o}"),
            Some('b') => format!("{size:b}"),
            Some('c') => {
                let one = u32::try_from(value).ok().and_then(char::from_u32)?;
                return Some(self.pad("", one.into(), false));
            }
            Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%') => return self.float(value as f64),
            _ => return None,
        };
        if self.digits.is_some() {
            return None;
        }
        Some(self.pad(self.sign(value < 0), body, true))
    }

    pub(crate) fn float(&self, value: f64) -> Option<String> {
        let size = libm::fabs(value);
        let digits = self.digits.unwrap_or(6);
        let body = if !size.is_finite() {
            match self.kind {
                Some('%') => float(size) + "%",
                _ => float(size),
            }
        } else {
            match self.kind {
                None => match self.digits {
                    None => float(size),
                    Some(digits) => {
                        // As `%g`, but always with a point.
                        let text = general(size, digits, false);
                        match text.contains(['.', 'e']) {
                            true => text,
                            false => text + ".0",
                        }
                    }
                },
                Some('f' | 'F') => format!("{size:.digits$}"),
                Some('e') => scientific(size, digits),
                Some('E') => scientific(size, digits).to_uppercase(),
                Some('g' | 'n') => general(size, digits, self.keep),
                Some('G') => general(size, digits, self.keep).to_uppercase(),
                Some('%') => format!("{:.digits$}%", size * 100.0),
                _ => return None,
            }
        };
        Some(self.pad(self.sign(value.is_sign_negative()), body, true))
    }
}

/// A comma between thousands.
fn grouped(body: &str, comma: char) -> String {
    let end = body.find(|c: char| !c.is_ascii_digit());
    let (whole, rest) = body.split_at(end.unwrap_or(body.len()));
    let mut out = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(comma);
        }
        out.push(digit);
    }
    out + rest
}

/// To so many digits behind the point, or before it if less than nothing: the nearest, and
/// of two as near the even one.
pub(crate) fn round(value: f64, digits: i64) -> f64 {
    if !value.is_finite() || digits > 300 {
        return value;
    }
    if digits >= 0 {
        return format!("{value:.*}", digits as usize)
            .parse()
            .unwrap_or(value);
    }
    if digits < -308 {
        return 0.0;
    }
    let ten = libm::pow(10.0, -digits as f64);
    libm::rint(value / ten) * ten
}

/// Digits of any kind, with single underscores in between.
fn digits(text: &str) -> Option<String> {
    let sound = !text.starts_with('_') && !text.ends_with('_') && !text.contains("__");
    (sound && !text.is_empty()).then(|| text.replace('_', ""))
}

/// What `int(text, base)` reads.
pub(crate) fn read_int(text: &str, base: u32) -> Option<i64> {
    let text = text.trim();
    let (negative, body) = match text.strip_prefix('-') {
        Some(body) => (true, body),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let body = body.to_ascii_lowercase();
    let prefixed = [("0x", 16), ("0o", 8), ("0b", 2)]
        .into_iter()
        .find_map(|(prefix, its)| body.strip_prefix(prefix).map(|rest| (rest, its)));
    let (body, base) = match prefixed {
        Some((rest, its)) if base == 0 || base == its => (rest.trim_start_matches('_'), its),
        _ if base == 0 => (&*body, 10),
        _ => (&*body, base),
    };
    if !(2..=36).contains(&base) || !body.starts_with(|c: char| c.is_digit(base)) {
        return None;
    }
    let value = i64::from_str_radix(&digits(body)?, base).ok()?;
    Some(if negative { -value } else { value })
}

/// What `float(text)` reads.
pub(crate) fn read_float(text: &str) -> Option<f64> {
    let text = text.trim();
    let bare = text.strip_prefix(['-', '+']).unwrap_or(text);
    let named = ["inf", "infinity", "nan"];
    if named.iter().any(|name| bare.eq_ignore_ascii_case(name)) {
        return text.parse().ok();
    }
    if !bare.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    digits(bare)?;
    text.replace('_', "").parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_are_written_as_python_does() {
        for (value, text) in [
            (60.0, "60.0"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (1e16, "1e+16"),
            (123_456_789_012_345.6, "123456789012345.6"),
            (-1.5e-9, "-1.5e-09"),
            (-0.0, "-0.0"),
        ] {
            assert_eq!(float(value), text);
        }
    }
}
