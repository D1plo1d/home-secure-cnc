// SPDX-License-Identifier: AGPL-3.0-or-later

//! Puts the app's script into its page, as a device serves one document. It is packed there,
//! which makes the page less than half as long.

use flate2::{Compression, write::DeflateEncoder};
use std::io::Write;
use std::{env, fs, path::Path, process::Command};

include!("../../web/slim.rs");

fn main() {
    println!("cargo:rerun-if-changed=../../web/slim.rs");
    let app = Path::new("../../web/shop-app");
    println!("cargo:rerun-if-changed={}", app.display());
    let page = fs::read_to_string(app.join("index.html")).expect("the page");
    let read = |name| slim(&fs::read_to_string(app.join(name)).expect("the script"));
    let (wire, script) = (wire(app), read("app.js"));
    let strict = "\"use strict\";\n";
    assert_eq!(script.matches(strict).count(), 1);
    let script = script.replace(strict, &format!("{strict}{wire}"));
    let filled = "const SLICER_FROM = [\"SLICER_FROM\"];";
    assert_eq!(script.matches(filled).count(), 1);
    let script = script.replace(filled, &format!("const SLICER_FROM = {:?};", slicer()));
    let link = "<script src=\"app.js\"></script>";
    assert_eq!(page.matches(link).count(), 1, "one script");
    // The AGPL asks that whoever uses the app can get the source of what they use.
    let page = page.replace("SOURCE</p>", &format!("{}</p>", source()));
    // A script of its own, so that what it calls something is known to all of the page.
    let start = "const app = document.createElement(\"script\");\napp.textContent =";
    let page = page.replace(
        link,
        &format!(
            "<script>\n\"use strict\";\n{{\n{}{start} unpack(\"{}\", {});\ndocument.body.append(app);\n}}\n</script>",
            read("unpack.js"),
            packed(&script),
            script.len()
        ),
    );
    let out = env::var("OUT_DIR").expect("set by cargo");
    fs::write(Path::new(&out).join("app.html"), page).expect("room for the app");
}

/// By deflate, in base64: `web/shop-app/unpack.js` undoes it.
fn packed(script: &str) -> String {
    let mut out = DeflateEncoder::new(Vec::new(), Compression::best());
    out.write_all(script.as_bytes()).expect("memory");
    let bytes = out.finish().expect("memory");
    let sign = |bits: u32| {
        const SIGNS: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        char::from(SIGNS[(bits & 63) as usize])
    };
    let mut text = String::with_capacity(bytes.len() / 3 * 4 + 4);
    for three in bytes.chunks(3) {
        let byte = |i: usize| three.get(i).map_or(0, |b| u32::from(*b));
        let all = byte(0) << 16 | byte(1) << 8 | byte(2);
        text.extend([sign(all >> 18), sign(all >> 12)]);
        text.push(if three.len() > 1 { sign(all >> 6) } else { '=' });
        text.push(if three.len() > 2 { sign(all) } else { '=' });
    }
    text
}

/// The app's messages and Home Secure's reader and writer of such, as the page has them: in
/// one script, `joined`, `encode`, `decode` and `messages`.
fn wire(app: &Path) -> String {
    let proto = Path::new("../../home-safe/web/bootstrap/www/proto.js");
    println!("cargo:rerun-if-changed={}", proto.display());
    let read = |path: &Path| slim(&fs::read_to_string(path).expect("the script"));
    let (proto, messages) = (read(proto), read(&app.join("messages.js")));
    let names = |script: &str, what: &str| -> Vec<String> {
        let start = format!("export {what} ");
        let lines = script.lines().filter_map(|line| line.strip_prefix(&start));
        let word = |rest: &str| {
            rest.split(|c: char| !c.is_alphanumeric())
                .next()
                .map(String::from)
        };
        lines.filter_map(word).collect()
    };
    // Inside of a function, as a page has a `Request` and a `File` of its own.
    let part = |script: &str, names: &[String]| {
        let script = script.replace("export ", "");
        format!(
            "(() => {{\n{script}\nreturn {{ {} }};\n}})();\n",
            names.join(", ")
        )
    };
    let functions = names(&proto, "function");
    assert_eq!(functions, ["joined", "encode", "decode"]);
    let all = names(&messages, "const");
    format!(
        "const {{ joined, encode, decode }} = {}const messages = {}",
        part(&proto, &functions),
        part(&messages, &all)
    )
}

/// Where a browser finds the newest slicer for each interface that one has needed, as
/// `<major>.<minor>/cura.slicer`, the best place first: `HS_SLICER`, or this repository on GitHub, or nowhere for an app
/// whose source is elsewhere.
fn slicer() -> Vec<String> {
    println!("cargo:rerun-if-env-changed=HS_SLICER");
    if let Ok(at) = env::var("HS_SLICER") {
        return vec![at];
    }
    if env::var("HS_SOURCE").is_ok() {
        return Vec::new();
    }
    let (project, path) = ("D1plo1d/home-secure-cnc", "web/slicer/releases/");
    vec![
        format!("https://raw.githubusercontent.com/{project}/main/{path}"),
        // Copies of what GitHub has, for when that does not answer.
        format!("https://cdn.jsdelivr.net/gh/{project}@main/{path}"),
    ]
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
