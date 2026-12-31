// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Reads a language of `words/`, for build scripts: a line is what is said in English, what that is in the other language and,
// if a person has checked it, who that was and what they saw, by a number that is another as soon as either is changed.

/// The languages, by what they call themselves.
const TONGUES: [(&str, &str); 8] = [
    ("cs", "Čeština"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("fr", "Français"),
    ("it", "Italiano"),
    ("ja", "日本語"),
    ("pl", "Polski"),
    ("uk", "Українська"),
];

struct Said {
    english: String,
    is: String,
    /// Whether a person has checked it as it is now.
    checked: bool,
}

/// FNV-1a, as `tools/words/words.mjs` has it.
fn seen(english: &str, is: &str) -> String {
    let mut n = 0x811c_9dc5_u32;
    for byte in english.bytes().chain(*b"\t").chain(is.bytes()) {
        n = (n ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    }
    format!("{n:08x}")
}

fn said(words: &std::path::Path, code: &str) -> Vec<Said> {
    let path = words.join(format!("{code}.tsv"));
    println!("cargo:rerun-if-changed={}", path.display());
    let text = std::fs::read_to_string(&path).expect("the language");
    let line = |line: &str| {
        let mut parts = line.split('\t');
        let (english, is) = (parts.next()?, parts.next()?);
        let by = parts.next().and_then(|by| by.rsplit(' ').next());
        let checked = by.is_some_and(|by| by == seen(english, is));
        #[rustfmt::skip]
        return Some(Said { english: english.into(), is: is.into(), checked });
    };
    text.lines().filter_map(line).collect()
}
