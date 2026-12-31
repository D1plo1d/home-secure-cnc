// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the web app of a workshop gets from its device when it needs it: the screens to set a
//! printer up and for assemblies, what reads barcodes, Klipper's settings for some printers
//! (`web/printers`), which have to go with the firmware that reads them, and other languages (`words`).
//!
//! The slicers are not in here, nor the lists of printers and filaments, but only which ones a
//! firmware was made with ([`RELEASES`]). They are files that a device has on its SD card or a
//! browser keeps, and that can be newer than the firmware: `docs/slicer.md`. The one for
//! printers is Cura, ported to WebAssembly in <https://github.com/D1plo1d/cura-wasm>, with a
//! screen of its own (`web/slicer`); there is one for laser cutters (`web/cutter`) and one for
//! mills (`web/mill`), one for circuit boards (`web/board`), and one that reads STEP files
//! (`web/step`).

#![no_std]
#![forbid(unsafe_code)]

macro_rules! part {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".gz")) as &[u8],
        )
    };
}

const PARTS: &[(&str, &[u8])] = &[
    #[cfg(feature = "drives")]
    part!("setup.js"),
    #[cfg(feature = "drives")]
    part!("macros.js"),
    #[cfg(feature = "drives")]
    part!("tapes.js"),
    #[cfg(feature = "drives")]
    part!("klipper.json"),
    #[cfg(feature = "drives")]
    part!("prusa.js"),
    #[cfg(feature = "drives")]
    part!("prusa.json"),
    #[cfg(feature = "relay")]
    part!("relay.js"),
    #[cfg(feature = "relay")]
    part!("relay.json"),
    part!("bgcode.js"),
    part!("scan.js"),
    part!("drawing.js"),
    part!("assembly.js"),
    part!("book.js"),
    part!("film.js"),
    part!("words.js"),
    part!("words-en.json"),
    part!("words-cs.json"),
    part!("words-de.json"),
    part!("words-es.json"),
    part!("words-fr.json"),
    part!("words-it.json"),
    part!("words-ja.json"),
    part!("words-pl.json"),
    part!("words-uk.json"),
];

/// The interfaces between the app and a slicer that this app has, by semantic version: of
/// each major version that it still speaks, the newest that it knows. `docs/slicer.md` says
/// when to raise which number.
pub static INTERFACES: &[(u16, u16, u16)] = &[(1, 6, 0)];

macro_rules! releases {
    ($($name:literal)*) => {
        /// The releases of the slicers and of the lists that this was made with, for
        /// `hs_shop::Slicer`: for prints, mills, STEP files and lasers, the lists,
        /// and for circuit boards.
        pub static RELEASES: &[&[u8]] =
            &[$(include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".record"))),*];

        /// The same, as they are released (`docs/slicer.md`, "The file"), for those that give
        /// them to a device.
        #[cfg(feature = "files")]
        pub static FILES: &[&[u8]] =
            &[$(include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".slicer"))),*];
    };
}
releases!("cura" "mill" "step" "laser" "lists" "board");

/// One of the files, compressed with gzip, by its name.
pub fn part(name: &str) -> Option<&'static [u8]> {
    PARTS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, bytes)| *bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interface_that_is_written_down_is_the_one_that_the_app_has() {
        extern crate std;
        let (major, minor, patch) = INTERFACES[INTERFACES.len() - 1];
        let heading = std::format!("\n## The interface, version {major}.{minor}.{patch}\n");
        assert!(include_str!("../../../docs/slicer.md").contains(&heading));
        // One for each major version, the newest last.
        assert!(INTERFACES.windows(2).all(|two| two[0].0 < two[1].0));
    }

    #[test]
    fn has_what_the_app_asks_for() {
        for &(name, bytes) in PARTS {
            assert!(bytes.starts_with(&[0x1f, 0x8b]), "{name}");
            assert_eq!(part(name), Some(bytes));
        }
        assert!(part("nothing").is_none());
    }

    /// The engine is kept built: `web/cutter/build.sh` makes it anew. That it is also in the
    /// release, `web/slicer/pack.py check` says.
    #[test]
    fn the_lasers_engine_is_built_from_what_is_here() {
        extern crate std;
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let sums = std::process::Command::new("web/cutter/sources.sh")
            .current_dir(root)
            .output()
            .expect("sha256sum");
        let known = include_str!("../../../web/cutter/engine.txt");
        assert_eq!(std::str::from_utf8(&sums.stdout).unwrap(), known);
    }

    /// So is the mill's: `web/mill/build.sh`.
    #[test]
    fn the_mills_engine_is_built_from_what_is_here() {
        extern crate std;
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let sums = std::process::Command::new("web/mill/sources.sh")
            .current_dir(root)
            .output()
            .expect("sha256sum");
        let known = include_str!("../../../web/mill/engine.txt");
        assert_eq!(std::str::from_utf8(&sums.stdout).unwrap(), known);
    }

    /// And that for circuit boards: `web/board/build.sh`.
    #[test]
    fn the_engine_for_boards_is_built_from_what_is_here() {
        extern crate std;
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let sums = std::process::Command::new("web/board/sources.sh")
            .current_dir(root)
            .output()
            .expect("sha256sum");
        let known = include_str!("../../../web/board/engine.txt");
        assert_eq!(std::str::from_utf8(&sums.stdout).unwrap(), known);
    }

    /// It is part of the printer's firmware. CI checks that all of that fits; this
    /// says early what has grown.
    #[test]
    fn is_small() {
        let is_language = |name: &str| name.starts_with("words-");
        let all = PARTS.iter().filter(|(name, _)| !is_language(name));
        let size: usize = all.map(|(_, b)| b.len()).sum();
        assert!(size < 150_000, "{size}");
        // What is said, in English and in each other language.
        for (name, bytes) in PARTS.iter().filter(|(name, _)| is_language(name)) {
            assert!(bytes.len() < 48_000, "{name}: {}", bytes.len());
        }
    }

    /// Every one of Klipper's settings that is offered is one that the firmware
    /// takes.
    #[test]
    fn klippers_settings_are_understood() {
        extern crate std;
        let text = include_str!("../../../web/printers/klipper.json");
        let all: serde_json::Value = serde_json::from_str(text).unwrap();
        let configs = all["configs"].as_object().unwrap();
        for (name, config) in configs {
            let mut settings = std::string::String::from(config["settings"].as_str().unwrap());
            // What a person has to say about each.
            settings += "[home_secure]\nfilament_path: 400\n";
            if name.contains("cr30") {
                settings += "belt_clear: 250\n";
            }
            let read = hs_cnc::Settings::read(&settings);
            assert!(read.is_ok(), "{name}: {read:?}\n{settings}");
        }
        assert!(configs.len() > 50);
    }
}
