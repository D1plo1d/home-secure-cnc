// SPDX-License-Identifier: AGPL-3.0-or-later

//! Puts what the screens say in other languages (`words/`) into tables.

use std::collections::HashMap;
use std::path::Path;
use std::{env, fs};

include!("../../words/read.rs");

fn main() {
    let words = Path::new("../../words");
    println!("cargo:rerun-if-changed=../../words/read.rs");
    println!("cargo:rerun-if-changed=../../words/screen.txt");
    let list = fs::read_to_string(words.join("screen.txt")).expect("what the screens say");
    let mut english: Vec<&str> = list.lines().collect();
    english.sort_unstable();
    english.dedup();
    // Those with something in the middle, and what says the most itself first.
    let own = |i: usize| {
        let parts = english[i].split('{');
        parts
            .enumerate()
            .map(|(k, part)| part.len() - if k > 0 { 2 } else { 0 })
            .sum::<usize>()
    };
    let mut patterns: Vec<usize> = (0..english.len())
        .filter(|i| english[*i].contains('{'))
        .collect();
    patterns.sort_by_key(|i| (usize::MAX - own(*i), *i));
    let mut out = format!(
        "static ENGLISH: Texts = {};\nstatic PATTERNS: &[u16] = &{patterns:?};\nstatic TONGUES: &[Tongue] = &[\n",
        texts(english.iter().copied())
    );
    for (code, _) in TONGUES {
        let all = said(words, code);
        let is: HashMap<&str, &str> = all.iter().map(|it| (&*it.english, &*it.is)).collect();
        let mine = english.iter().map(|it| is.get(it).copied().unwrap_or(""));
        let mine = texts(mine);
        let checked = all.iter().all(|it| it.checked);
        out += &format!("Tongue {{ code: {code:?}, is_checked: {checked}, all: {mine} }},\n");
    }
    out += "];\n";
    let to = env::var("OUT_DIR").expect("set by cargo");
    fs::write(Path::new(&to).join("tongues.rs"), out).expect("room");
}

/// All of them behind each other, and where each ends.
fn texts<'a>(all: impl Iterator<Item = &'a str>) -> String {
    let (mut text, mut ends) = (String::new(), Vec::new());
    for one in all {
        text += one;
        ends.push(u16::try_from(text.len()).expect("less than 64 kB"));
    }
    format!("Texts {{ text: {text:?}, ends: &{ends:?} }}")
}
