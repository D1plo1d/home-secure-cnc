// SPDX-License-Identifier: AGPL-3.0-or-later

//! Puts the app's script into its page, as a device serves one document.

use protobuf::descriptor::field_descriptor_proto::{Label, Type};
use std::{env, fs, path::Path, process::Command};

include!("../../web/slim.rs");

fn main() {
    println!("cargo:rerun-if-changed=../../web/slim.rs");
    let app = Path::new("../../web/shop-app");
    println!("cargo:rerun-if-changed={}", app.display());
    let page = fs::read_to_string(app.join("index.html")).expect("the page");
    let read = |name| slim(&fs::read_to_string(app.join(name)).expect("the script"));
    let (wire, script) = (read("wire.js"), read("app.js"));
    let strict = "\"use strict\";\n";
    assert_eq!(script.matches(strict).count(), 1);
    let script = script.replace(strict, &format!("{strict}{}{wire}", schema()));
    assert!(
        !script.contains("</script"),
        "it would end the script early"
    );
    let filled = "const SLICER_FROM = \"SLICER_FROM\";";
    assert_eq!(script.matches(filled).count(), 1);
    let script = script.replace(filled, &format!("const SLICER_FROM = {:?};", slicer()));
    let link = "<script src=\"app.js\"></script>";
    assert_eq!(page.matches(link).count(), 1, "one script");
    let page = page.replace(link, &format!("<script>\n{script}</script>"));
    // The AGPL asks that whoever uses the app can get the source of what they use.
    let page = page.replace("SOURCE</p>", &format!("{}</p>", source()));
    let out = env::var("OUT_DIR").expect("set by cargo");
    fs::write(Path::new(&out).join("app.html"), page).expect("room for the app");
}

/// What the app says and hears, for `web/shop-app/wire.js`: every message of
/// `proto/shop.proto` that is in one of these.
fn schema() -> String {
    println!("cargo:rerun-if-changed=../../proto");
    let set = protobuf_parse::Parser::new()
        .pure()
        .include("../../proto")
        .input("../../proto/shop.proto")
        .file_descriptor_set()
        .expect("the schema");
    let of = |name: &str| {
        let mut messages = set.file[0].message_type.iter();
        messages.find(|message| message.name() == name)
    };
    let mut names: Vec<String> = ["Request", "Answer", "Release"].map(String::from).into();
    let mut out = String::from("const SCHEMA = {");
    let mut at = 0;
    while let Some(name) = names.get(at).cloned() {
        at += 1;
        out += &format!("{name}:{{");
        for field in &of(&name).expect("a message").field {
            let kind = field.type_name().rsplit('.').next().unwrap_or("");
            let kind = match field.type_() {
                Type::TYPE_UINT32 | Type::TYPE_UINT64 | Type::TYPE_ENUM => "u",
                Type::TYPE_SINT32 => "z",
                Type::TYPE_BOOL => "o",
                Type::TYPE_FLOAT => "f",
                Type::TYPE_FIXED32 => "x",
                Type::TYPE_STRING => "s",
                Type::TYPE_BYTES => "b",
                Type::TYPE_MESSAGE => kind,
                other => panic!("wire.js does not know {other:?}"),
            };
            if field.type_() == Type::TYPE_MESSAGE && !names.iter().any(|name| name == kind) {
                names.push(kind.into());
            }
            let many = field.label() == Label::LABEL_REPEATED;
            // What is one of several, or optional, or a message, is there or not.
            let there = field.oneof_index.is_some() || field.type_() == Type::TYPE_MESSAGE;
            let how = [",2", "", ",1"][usize::from(many) * 2 + usize::from(!many && !there)];
            out += &format!("{}:[{},\"{kind}\"{how}],", field.name(), field.number());
        }
        out += "},";
    }
    out + "};\n"
}

/// Where a browser finds the newest slicer for each interface that one has needed, as
/// `<major>.<minor>/cura.slicer`: `HS_SLICER`, or this repository on GitHub, or nowhere for an app
/// whose source is elsewhere.
fn slicer() -> String {
    println!("cargo:rerun-if-env-changed=HS_SLICER");
    if let Ok(at) = env::var("HS_SLICER") {
        return at;
    }
    if env::var("HS_SOURCE").is_ok() {
        return String::new();
    }
    "https://raw.githubusercontent.com/D1plo1d/home-secure-cnc/main/web/slicer/releases/".into()
}

fn commit(what: &str) -> Option<String> {
    let mut git = Command::new("git");
    git.arg("rev-parse");
    if let Some(short) = what.strip_prefix("short ") {
        git.args(["--short=12", short]);
    } else {
        git.arg(what);
    }
    let out = git.output().ok().filter(|out| out.status.success())?;
    Some(String::from_utf8(out.stdout).ok()?.trim().into())
}

/// Where the source of this very version is.
fn source() -> String {
    println!("cargo:rerun-if-env-changed=HS_SOURCE");
    if let Ok(source) = env::var("HS_SOURCE") {
        return source;
    }
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
    let at = commit("short HEAD").map_or(String::new(), |c| format!(", version {c}"));
    format!("github.com/D1plo1d/home-secure-cnc{at}")
}
