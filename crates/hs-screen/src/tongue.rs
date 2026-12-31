// SPDX-License-Identifier: AGPL-3.0-or-later

//! The screens in another language. They are all written in English, and each text is put into the other as it gets onto the
//! screen, as the app does it (`home-safe/web/words/words.js`). What has no translation stays as it is.

use alloc::string::String;
use alloc::vec::Vec;

/// Texts behind each other, and where each ends.
struct Texts {
    text: &'static str,
    ends: &'static [u16],
}

impl Texts {
    fn at(&self, i: usize) -> &'static str {
        let from = i.checked_sub(1).map_or(0, |i| self.ends[i]);
        &self.text[usize::from(from)..usize::from(self.ends[i])]
    }
}

/// Another language.
pub struct Tongue {
    /// As `de`.
    pub code: &'static str,
    /// Whether people have checked all of it.
    pub is_checked: bool,
    all: Texts,
}

include!(concat!(env!("OUT_DIR"), "/tongues.rs"));

const COLOURS: &str =
    " white black grey red orange yellow green blue purple pink brown clear silk matte ";

/// The one with this code, if it is there.
pub fn find(code: &str) -> Option<&'static Tongue> {
    TONGUES.iter().find(|it| it.code == code)
}

impl PartialEq for Tongue {
    fn eq(&self, other: &Self) -> bool {
        self.code == other.code
    }
}

impl core::fmt::Debug for Tongue {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code)
    }
}

impl Tongue {
    /// A text in this language, if there is a translation of any of it.
    pub fn put(&self, text: &str) -> Option<String> {
        let trimmed: Vec<&str> = text.split_whitespace().collect();
        self.whole(&trimmed.join(" "))
    }

    fn exact(&self, text: &str) -> Option<&'static str> {
        let (mut low, mut high) = (0, ENGLISH.ends.len());
        while low < high {
            let middle = (low + high) / 2;
            match ENGLISH.at(middle) < text {
                true => low = middle + 1,
                false => high = middle,
            }
        }
        let is_it = low < ENGLISH.ends.len() && ENGLISH.at(low) == text;
        is_it.then(|| self.all.at(low)).filter(|is| !is.is_empty())
    }

    fn whole(&self, text: &str) -> Option<String> {
        if let Some(is) = self.exact(text) {
            return Some(is.into());
        }
        let all: Vec<&str> = sentences(text).collect();
        let each: Vec<_> = match all.len() {
            0 | 1 => Vec::new(),
            _ => all.iter().map(|one| self.one(one)).collect(),
        };
        let join = |each: &[Option<String>]| {
            let mut out = String::new();
            for (k, (is, was)) in each.iter().zip(&all).enumerate() {
                out += is.as_deref().unwrap_or(was);
                // Japanese has no space after a sentence.
                if k + 1 < all.len() && (self.code != "ja" || is.is_none()) {
                    out.push(' ');
                }
            }
            out
        };
        if !each.is_empty() && each.iter().all(Option::is_some) {
            return Some(join(&each));
        }
        if let Some(is) = self.one(text) {
            return Some(is);
        }
        if each.iter().any(Option::is_some) {
            return Some(join(&each));
        }
        // Things that are listed.
        let parts: Vec<&str> = text.split(" · ").collect();
        let each: Vec<_> = match parts.len() {
            0 | 1 => Vec::new(),
            _ => parts.iter().map(|part| self.whole(part)).collect(),
        };
        each.iter().any(Option::is_some).then(|| {
            let each = each.iter().zip(&parts);
            let all: Vec<&str> = each.map(|(is, was)| is.as_deref().unwrap_or(was)).collect();
            all.join(" · ")
        })
    }

    /// One sentence.
    fn one(&self, text: &str) -> Option<String> {
        if let Some(is) = self.exact(text) {
            return Some(is.into());
        }
        for i in PATTERNS.iter().map(|i| usize::from(*i)) {
            let Some(found) = within(ENGLISH.at(i), text) else {
                continue;
            };
            let is = self.all.at(i);
            if is.is_empty() {
                continue;
            }
            let mut parts = is.split('{');
            let mut out = String::from(parts.next().unwrap_or(""));
            for part in parts {
                let (which, rest) = part.split_once('}')?;
                let what = found.get(which.parse::<usize>().ok()? - 1)?;
                match self.whole(what.trim()) {
                    Some(is) => {
                        let ahead = what.len() - what.trim_start().len();
                        out += &what[..ahead];
                        out += &is;
                        out += &what[ahead + what.trim().len()..];
                    }
                    None => out += what,
                }
                out += rest;
            }
            return Some(out);
        }
        // `silk black PLA`: what it is made of comes first in all of them.
        let words: Vec<&str> = text.split(' ').collect();
        let is_look = |word: &&str| {
            let at = COLOURS.find(*word);
            at.is_some_and(|at| at > 0 && COLOURS[at - 1..].starts_with(' '))
                && COLOURS[..].contains(&alloc::format!(" {word} "))
        };
        let looks = words.iter().take_while(|word| is_look(word)).count();
        if looks == 0 || !(1..=2).contains(&(words.len() - looks)) {
            return None;
        }
        let mut out = words[looks..].join(" ");
        for word in words[..looks].iter().rev() {
            out.push(' ');
            out += self.exact(word).unwrap_or(word);
        }
        Some(out)
    }
}

/// What stands where in it something else can, if it is this text.
fn within<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let mut parts = pattern.split('{');
    let mut before = parts.next()?;
    let mut rest = text.strip_prefix(before)?;
    let mut found = Vec::new();
    while let Some(part) = parts.next() {
        let (_, literal) = part.split_once('}')?;
        let is_last = parts.as_str_is_empty();
        let end = match is_last {
            true => rest.strip_suffix(literal)?.len(),
            false => rest.find(literal)?,
        };
        let is = &rest[..end];
        // No sentence of its own, nor the rest of one where only something like ` · 3 m` can follow.
        let goes_on = before.ends_with(char::is_alphabetic)
            && is.trim_start().starts_with(char::is_alphabetic);
        if goes_on || sentences(is).nth(1).is_some() {
            return None;
        }
        found.push(is);
        rest = &rest[end + literal.len()..];
        before = literal;
    }
    (!found.is_empty() && rest.is_empty()).then_some(found)
}

/// Whether there is anything left to split.
trait IsEmpty {
    fn as_str_is_empty(&self) -> bool;
}

impl IsEmpty for core::str::Split<'_, char> {
    fn as_str_is_empty(&self) -> bool {
        self.clone().next().is_none()
    }
}

/// The sentences of a text.
fn sentences(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    core::iter::from_fn(move || {
        let text = rest?;
        let ends = text.match_indices(' ').map(|(at, _)| at).find(|at| {
            let before = &text[..*at];
            before.ends_with(['.', '?', '!', '…'])
                && !before.ends_with(" no.")
                && !matches!(before, "no." | "No.")
                && text[*at + 1..].starts_with(|c: char| c.is_uppercase() || c == '“')
        });
        rest = ends.map(|at| &text[at + 1..]);
        Some(ends.map_or(text, |at| &text[..at]))
    })
}
