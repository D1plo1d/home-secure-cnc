// SPDX-License-Identifier: AGPL-3.0-or-later

//! Puts together what a device serves on request: the settings of printers, and what
//! barcodes are on.

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::{env, fs};

/// Bytes in a signature: ML-DSA-44.
const SIGNATURE: usize = 2420;

include!("../../web/slim.rs");

fn main() {
    println!("cargo:rerun-if-changed=../../web/slim.rs");
    let from = Path::new("../../web/slicer");
    println!("cargo:rerun-if-changed={}", from.display());
    let out = PathBuf::from(env::var("OUT_DIR").expect("set by cargo"));
    // The slicer as it is released: length[2] ‖ record ‖ signature ‖ the slicer itself. This
    // firmware knows which one it was made with, and does not have it in it.
    let newest = fs::read_dir(from.join("releases"))
        .expect("the releases")
        .filter_map(|dir| {
            let dir = dir.ok()?.file_name().into_string().ok()?;
            let (major, minor) = dir.split_once('.')?;
            let has = from
                .join("releases")
                .join(&dir)
                .join("cura.slicer")
                .exists();
            has.then_some((major.parse::<u16>().ok()?, minor.parse::<u16>().ok()?))
        })
        .max()
        .map(|(major, minor)| format!("releases/{major}.{minor}/cura.slicer"));
    let whole = fs::read(from.join(newest.expect("a release"))).expect("the slicer");
    let len = usize::from(u16::from_be_bytes([whole[0], whole[1]]));
    fs::write(out.join("release"), &whole[2..2 + len - SIGNATURE]).expect("room");
    fs::write(out.join("pack"), &whole[2 + len..]).expect("room");

    // Every printer that Cura knows. Most of what is said of one is said of others
    // too, so each saying is kept once: `t` has pairs of a name and a value, and an
    // object is the numbers of its pairs, `{"d": [..]}`.
    let mut text = String::new();
    GzDecoder::new(fs::File::open(from.join("cura/printers.json.gz")).expect("the printers"))
        .read_to_string(&mut text)
        .expect("the printers");
    let all: Map<String, Value> = serde_json::from_str(&text).expect("the printers");
    let mut table = Table::default();
    let mut printers: Map<String, Value> = all
        .into_iter()
        .map(|(id, printer)| (id, table.shorten(printer)))
        .collect();
    table.sort(printers.values_mut());
    let printers = json!({ "t": table.pairs, "p": printers });
    fs::write(
        out.join("printers.json.gz"),
        gzip(printers.to_string().as_bytes()),
    )
    .expect("room");

    laser(&from.join("../cutter"), from, &out);

    // What the app fetches to set a printer up, to read a spool's barcode, and to open an
    // assembly.
    let web = Path::new("../../web");
    for (name, path) in [
        ("setup.js", "shop-app/setup.js"),
        ("scan.js", "shop-app/scan.js"),
        ("drawing.js", "cutter/drawing.js"),
        ("assembly.js", "shop-app/assembly.js"),
        ("book.js", "shop-app/book.js"),
        ("film.js", "../home-safe/web/film/film.js"),
        ("klipper.json", "printers/klipper.json"),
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
    let filaments = web.join("filament/filaments.json.gz");
    println!("cargo:rerun-if-changed={}", filaments.display());
    fs::copy(filaments, out.join("filaments.json.gz")).expect("the filaments");
}

/// The laser cutter's slicer: its page looks as the app does, and has its worker in it. The
/// same as `web/slicer/pack.py` does for Cura's.
fn laser(cutter: &Path, slicer: &Path, out: &Path) {
    println!("cargo:rerun-if-changed={}", cutter.display());
    let read = |path: PathBuf| fs::read_to_string(&path).expect("a part of the laser's slicer");
    let worker = json!(slim(&read(cutter.join("worker.js"))));
    let drawing = read(cutter.join("drawing.js")).replace("\nexport ", "\n");
    let toast = "function toast(text) { const t = $(\"toast\"); t.textContent = text; t.classList.add(\"on\"); setTimeout(() => t.classList.remove(\"on\"), 4000); }";
    let script = [
        format!("\"use strict\";\nconst WORKER = {worker};"),
        drawing,
        read(slicer.join("engine.js")),
        read(cutter.join("screen.js")),
        toast.into(),
        read(slicer.join("frame.js")),
    ];
    let script = slim(&script.join("\n")).replace("</script", "<\\/script");
    let app = read(slicer.join("../shop-app/index.html"));
    let style = app.split("<style>").nth(1).expect("the style");
    let style = slim(style.split("</style>").next().expect("its end"));
    let page = format!(
        "<!doctype html>\n<html lang=\"en\">\n<meta charset=\"utf-8\">\n<title>Laser</title>\n\
         <style>\n{style}</style>\n<div class=\"toast\" id=\"toast\" role=\"status\"></div>\n\
         <script>\n{script}</script>\n"
    );
    let page = gzip(page.as_bytes());
    let engine = gzip(&fs::read(cutter.join("engine.wasm")).expect("the laser's engine"));
    let pack = [&(page.len() as u32).to_be_bytes()[..], &page, &engine].concat();
    fs::write(out.join("laser.slicer"), pack).expect("room");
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

#[derive(Default)]
struct Table {
    pairs: Vec<Value>,
    known: HashMap<String, usize>,
    /// How each pair is to be sorted: how much is inside of what is inside of it, and itself.
    order: Vec<(usize, String)>,
}

impl Table {
    fn shorten(&mut self, value: Value) -> Value {
        match value {
            Value::Object(object) => {
                let pairs = object.into_iter().map(|(name, value)| {
                    let key = json!([name, value]).to_string();
                    if let Some(at) = self.known.get(&key) {
                        return *at;
                    }
                    let value = self.shorten(value);
                    let mut deep = 0;
                    each(&value, &mut |pair| deep = deep.max(self.order[pair].0 + 1));
                    self.order.push((deep, key.clone()));
                    self.pairs.push(json!([name, value]));
                    self.known.insert(key, self.pairs.len() - 1);
                    self.pairs.len() - 1
                });
                json!({ "d": pairs.collect::<Vec<_>>() })
            }
            Value::Array(list) => list.into_iter().map(|v| self.shorten(v)).collect(),
            other => other,
        }
    }
}

impl Table {
    /// Puts pairs that are alike beside each other: gzip then takes a quarter less.
    fn sort<'a>(&mut self, printers: impl Iterator<Item = &'a mut Value>) {
        let mut order: Vec<usize> = (0..self.pairs.len()).collect();
        order.sort_by_key(|&pair| &self.order[pair]);
        let mut now = vec![0; order.len()];
        for (to, from) in order.iter().enumerate() {
            now[*from] = to;
        }
        self.pairs = order.iter().map(|&pair| self.pairs[pair].take()).collect();
        for value in &mut self.pairs {
            renumber(value, &now);
        }
        printers.for_each(|value| renumber(value, &now));
    }
}

/// The numbers of the pairs in what [`Table::shorten`] made.
fn each(value: &Value, seen: &mut impl FnMut(usize)) {
    match value {
        Value::Object(object) => {
            let pairs = object["d"].as_array().expect("only those are left");
            pairs
                .iter()
                .filter_map(Value::as_u64)
                .for_each(|pair| seen(pair as usize));
        }
        Value::Array(list) => list.iter().for_each(|value| each(value, seen)),
        _ => {}
    }
}

fn renumber(value: &mut Value, now: &[usize]) {
    match value {
        Value::Object(object) => {
            for pair in object["d"].as_array_mut().expect("only those are left") {
                *pair = now[pair.as_u64().expect("a number") as usize].into();
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|value| renumber(value, now)),
        _ => {}
    }
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut out = GzEncoder::new(Vec::new(), Compression::best());
    out.write_all(bytes).expect("memory");
    out.finish().expect("memory")
}
