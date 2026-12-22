// SPDX-License-Identifier: GPL-3.0-or-later

//! Puts the app's script into its page, as a device serves one document.

use std::{env, fs, path::Path};

fn main() {
    let app = Path::new("../../web/shop-app");
    println!("cargo:rerun-if-changed={}", app.display());
    let page = fs::read_to_string(app.join("index.html")).expect("the page");
    let script = fs::read_to_string(app.join("app.js")).expect("the script");
    assert!(
        !script.contains("</script"),
        "it would end the script early"
    );
    let link = "<script src=\"app.js\"></script>";
    assert_eq!(page.matches(link).count(), 1, "one script");
    let page = page.replace(link, &format!("<script>\n{script}</script>"));
    let out = env::var("OUT_DIR").expect("set by cargo");
    fs::write(Path::new(&out).join("app.html"), page).expect("room for the app");
}
