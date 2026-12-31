// SPDX-License-Identifier: AGPL-3.0-or-later

//! Puts together what a device serves on request, and says which releases of the slicers this
//! was made with.

use flate2::{Compression, write::GzEncoder};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Bytes in a signature: ML-DSA-44.
const SIGNATURE: usize = 2420;

include!("../../web/slim.rs");
include!("../../words/read.rs");

fn main() {
    println!("cargo:rerun-if-changed=../../web/slim.rs");
    let out = PathBuf::from(env::var("OUT_DIR").expect("set by cargo"));
    let releases = Path::new("../../web/slicer/releases");
    println!("cargo:rerun-if-changed={}", releases.display());
    for name in ["cura", "mill", "step", "laser", "lists", "board"] {
        released(releases, name, &out);
    }

    // What the app fetches to set a printer up, to read a spool's barcode, to open an
    // assembly, and to run macros.
    let web = Path::new("../../web");
    for (name, path) in [
        ("setup.js", "shop-app/setup.js"),
        ("relay.js", "shop-app/relay.js"),
        ("prusa.js", "shop-app/prusa.js"),
        ("bgcode.js", "shop-app/bgcode.js"),
        ("scan.js", "shop-app/scan.js"),
        ("drawing.js", "cutter/drawing.js"),
        ("assembly.js", "shop-app/assembly.js"),
        ("book.js", "shop-app/book.js"),
        ("macros.js", "shop-app/macros.js"),
        ("tapes.js", "shop-app/tapes.js"),
        ("film.js", "../home-safe/web/film/film.js"),
        ("klipper.json", "printers/klipper.json"),
        ("relay.json", "printers/relay.json"),
    ] {
        let path = web.join(path);
        println!("cargo:rerun-if-changed={}", path.display());
        let mut text = fs::read_to_string(&path).expect(name);
        if name.ends_with(".json") {
            let value: Value = serde_json::from_str(&text).expect(name);
            text = value.to_string();
        } else {
            text = slim(&text);
        }
        for (module, global) in [("film.js", "hsFilm"), ("drawing.js", "hsDrawing")] {
            if name == module {
                text = global_script(global, &text);
            }
        }
        fs::write(out.join(format!("{name}.gz")), gzip(text.as_bytes())).expect("room");
    }

    // Other languages: what reads them, and each.
    let both = ["units.js", "words.js"].map(|name| {
        let path = Path::new("../../home-safe/web/words").join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        slim(&fs::read_to_string(&path).expect(name))
    });
    fs::write(out.join("words.js.gz"), gzip(both.join("\n").as_bytes())).expect("room");
    println!("cargo:rerun-if-changed=../../words/read.rs");
    // What is said in English is there once, and each language has the same in the same order.
    let first = said(Path::new("../../words"), TONGUES[0].0);
    let english: Vec<_> = first.into_iter().map(|it| it.english).collect();
    let keep = |code: &str, value: Value| {
        let path = out.join(format!("words-{code}.json.gz"));
        fs::write(path, gzip(value.to_string().as_bytes())).expect("room");
    };
    for (code, _) in TONGUES {
        let all = said(Path::new("../../words"), code);
        let checked = all.iter().filter(|it| it.checked).count();
        let mut by: HashMap<_, _> = all.into_iter().map(|it| (it.english, it.is)).collect();
        let is = english.iter().map(|it| by.remove(it).expect(it));
        let words = Value::from_iter(is);
        assert!(by.is_empty(), "words/{code}.tsv has more than the others");
        keep(
            code,
            serde_json::json!({ "checked": checked, "words": words }),
        );
    }
    keep("en", Value::from(english));

    // The settings of a CORE One that is driven in place of Prusa's firmware, each file by its name.
    let from = Path::new("../../tools/printers/prusa");
    println!("cargo:rerun-if-changed={}", from.display());
    let mut all = serde_json::Map::new();
    for file in fs::read_dir(from).expect("the settings") {
        let path = file.expect("a file").path();
        if path.extension().is_some_and(|it| it == "cfg") {
            let name = path.file_name().expect("it has one").to_string_lossy();
            let text = fs::read_to_string(&path).expect("it is text");
            all.insert(name.into(), text.into());
        }
    }
    let text = Value::Object(all).to_string();
    fs::write(out.join("prusa.json.gz"), gzip(text.as_bytes())).expect("room");
}

/// The newest release of a slicer: the whole file, as `<name>.slicer`, and its record alone.
/// The file is length[2] ‖ record ‖ signature ‖ the slicer itself, and firmware has only the
/// record in it.
fn released(releases: &Path, name: &str, out: &Path) {
    let file = format!("{name}.slicer");
    let dirs = fs::read_dir(releases).expect("the releases");
    let newest = dirs
        .filter_map(|dir| {
            let dir = dir.ok()?.path();
            let (major, minor) = dir.file_name()?.to_str()?.split_once('.')?;
            let place = (major.parse::<u16>().ok()?, minor.parse::<u16>().ok()?);
            dir.join(&file).exists().then(|| (place, dir.join(&file)))
        })
        .max();
    let whole = fs::read(newest.expect("a release").1).expect("the slicer");
    let len = usize::from(u16::from_be_bytes([whole[0], whole[1]]));
    let record = &whole[2..2 + len - SIGNATURE];
    fs::write(out.join(format!("{name}.record")), record).expect("room");
    fs::write(out.join(file), whole).expect("room");
}

/// A module as a script, whose exports are in one global object.
fn global_script(global: &str, module: &str) -> String {
    let exported = module.lines().filter_map(|line| {
        let line = line.strip_prefix("export ")?;
        let line = line.strip_prefix("async ").unwrap_or(line);
        let (_, rest) = line.split_once(' ')?;
        rest.split(|c: char| !c.is_alphanumeric() && c != '_')
            .next()
    });
    let names = exported.collect::<Vec<_>>().join(", ");
    let module = format!("\n{module}").replace("\nexport ", "\n");
    assert!(!module.contains("\nimport "), "it stands alone");
    format!("globalThis.{global} = (() => {{\n{module}\nreturn {{ {names} }};\n}})();\n")
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut out = GzEncoder::new(Vec::new(), Compression::best());
    out.write_all(bytes).expect("memory");
    out.finish().expect("memory")
}
