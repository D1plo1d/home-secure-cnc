// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Klipper's own files have of macros is read, if they are here (`tools/klipper/setup.sh`).

use hs_macro::Macros;

#[test]
fn reads_klippers_examples() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/klipper");
    for dir in ["config", "test/klippy"] {
        let Ok(files) = std::fs::read_dir(format!("{root}/{dir}")) else {
            return;
        };
        for file in files.filter_map(Result::ok) {
            let path = file.path();
            if path.extension().is_some_and(|e| e == "cfg") {
                let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
                if let Err(why) = Macros::read(&text) {
                    panic!("{path:?}: {why:?}");
                }
            }
        }
    }
}
