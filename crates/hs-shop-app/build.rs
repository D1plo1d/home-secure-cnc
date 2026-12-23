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
    let link = "<script src=\"app.js\"></script>";
    assert_eq!(page.matches(link).count(), 1, "one script");
    let page = page.replace(link, &format!("<script>\n{script}</script>"));
    // The AGPL asks that whoever uses the app can get the source of what they use.
    let page = page.replace("SOURCE</p>", &format!("{}</p>", source()));
    let out = env::var("OUT_DIR").expect("set by cargo");
    fs::write(Path::new(&out).join("app.html"), page).expect("room for the app");
}

/// Where the source of this very version is.
fn source() -> String {
    println!("cargo:rerun-if-env-changed=HS_SOURCE");
    if let Ok(source) = env::var("HS_SOURCE") {
        return source;
    }
    println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
    let commit = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok());
    let at = commit.map_or(String::new(), |c| format!(", version {}", c.trim()));
    format!("github.com/D1plo1d/home-secure-cnc{at}")
}
