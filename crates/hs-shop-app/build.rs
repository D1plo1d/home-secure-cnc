// SPDX-License-Identifier: AGPL-3.0-or-later

//! Puts the app's script into its page, as a device serves one document.

use std::{env, fs, path::Path, process::Command};

include!("../../web/slim.rs");

fn main() {
    println!("cargo:rerun-if-changed=../../web/slim.rs");
    let app = Path::new("../../web/shop-app");
    println!("cargo:rerun-if-changed={}", app.display());
    let page = fs::read_to_string(app.join("index.html")).expect("the page");
    let script = slim(&fs::read_to_string(app.join("app.js")).expect("the script"));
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

/// Where a browser can get the slicer of this very version for a printer that has none:
/// `HS_SLICER`, or this repository on GitHub, or nowhere for one that is changed.
fn slicer() -> String {
    println!("cargo:rerun-if-env-changed=HS_SLICER");
    if let Ok(at) = env::var("HS_SLICER") {
        return at;
    }
    match (env::var("HS_SOURCE"), commit("HEAD")) {
        (Err(_), Some(commit)) => format!(
            "https://raw.githubusercontent.com/D1plo1d/home-secure-cnc/{commit}/web/slicer/cura/slicer.pack"
        ),
        _ => String::new(),
    }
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
