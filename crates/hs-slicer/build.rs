// SPDX-License-Identifier: AGPL-3.0-or-later

//! Puts the slicer together as the files a device serves: one script, the
//! engine, and the settings of the printers at hand.

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Cura's own modules, in the order they need each other.
const MODULES: [&str; 6] = ["dom", "view", "scene", "tools", "settings", "core"];

fn main() {
    let from = Path::new("../../web/slicer");
    println!("cargo:rerun-if-changed={}", from.display());
    println!("cargo:rerun-if-env-changed=HS_PRINTERS");
    let out = PathBuf::from(env::var("OUT_DIR").expect("set by cargo"));
    let read = |name: &str| fs::read_to_string(from.join(name)).expect(name);

    // One script for a frame that has no address to load modules from.
    let mut script = String::from("globalThis.hsSlicer = (() => {\n\"use strict\";\n");
    for module in MODULES {
        for line in read(&format!("cura/{module}.js")).lines() {
            if !(line.starts_with("import ") && line.ends_with(';')) {
                script += line.strip_prefix("export ").unwrap_or(line);
                script.push('\n');
            }
        }
    }
    let page = serde_json::to_string(&read("prepare.html")).expect("text");
    script += &format!(
        "const PAGE = {page};\n{}\nreturn {{ prepare }};\n}})();\n",
        read("prepare.js")
    );
    fs::write(out.join("app.js.gz"), gzip(script.as_bytes())).expect("room");
    fs::write(
        out.join("worker.js.gz"),
        gzip(read("cura/worker.js").as_bytes()),
    )
    .expect("room");
    for name in ["cura.wasm.gz", "base.json.gz", "materials.json.gz"] {
        fs::copy(from.join("cura").join(name), out.join(name)).expect(name);
    }

    // The printers asked for, by Cura's names for them.
    let wanted = env::var("HS_PRINTERS").unwrap_or_else(|_| "creality_ender3,custom".into());
    let mut text = String::new();
    GzDecoder::new(fs::File::open(from.join("cura/printers.json.gz")).expect("the printers"))
        .read_to_string(&mut text)
        .expect("the printers");
    let all: serde_json::Value = serde_json::from_str(&text).expect("the printers");
    let mut list = String::from("&[\n");
    let mut names = String::from("&[");
    for id in wanted.split(',').map(str::trim) {
        let printer = all
            .get(id)
            .unwrap_or_else(|| panic!("HS_PRINTERS: Cura has no {id}"));
        let file = format!("{id}.json.gz");
        fs::write(out.join(&file), gzip(printer.to_string().as_bytes())).expect("room");
        list += &format!("(\"{id}\", include_bytes!(concat!(env!(\"OUT_DIR\"), \"/{file}\"))),\n");
        names += &format!("\"{id}\", ");
    }
    fs::write(
        out.join("printers.rs"),
        format!(
            "/// The slicer's settings for each printer, by Cura's name for it.\n\
             pub static PRINTERS: &[(&str, &[u8])] = {list}];\n\
             /// Cura's names for them.\npub const NAMES: &[&str] = {names}];\n"
        ),
    )
    .expect("room");
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut out = GzEncoder::new(Vec::new(), Compression::best());
    out.write_all(bytes).expect("memory");
    out.finish().expect("memory")
}
