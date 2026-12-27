// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the web app of a workshop gets from its device when it needs it: every printer that
//! Cura knows and Klipper's settings for some of them (`web/printers`), to set a printer up
//! with, and the table that says which filament a barcode is on (`web/filament`).
//!
//! The laser cutter's slicer is in here too ([`LASER`]), as it is small, and there is no other
//! way to get one. It is `web/cutter`, and speaks to the app as every slicer does.
//!
//! The slicer for mills (`web/mill`) and what reads STEP files (`web/step`) are not: they are
//! released and handed on as the one for printers is.
//!
//! The slicer for printers is not in here, but only which one a firmware was made with
//! ([`RELEASE`]). It is a file that devices get from the app or from each other, and that
//! can be newer than the firmware: `docs/slicer.md`. It is Cura, ported to WebAssembly in
//! <https://github.com/D1plo1d/cura-wasm>, with a screen of its own (`web/slicer`).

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

const PARTS: [(&str, &[u8]); 10] = [
    part!("printers.json"),
    part!("setup.js"),
    part!("scan.js"),
    part!("drawing.js"),
    part!("assembly.js"),
    part!("book.js"),
    part!("film.js"),
    part!("klipper.json"),
    part!("filaments.json"),
    ("laser.slicer", LASER),
];

/// The laser cutter's slicer: length\[4\] ‖ its page, by gzip ‖ its engine, by gzip.
pub static LASER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/laser.slicer"));

/// The interfaces between the app and a slicer that this app has, by semantic version: of
/// each major version that it still speaks, the newest that it knows. `docs/slicer.md` says
/// when to raise which number.
pub static INTERFACES: &[(u16, u16, u16)] = &[(1, 2, 0)];

/// The release of the slicer that this was made with, for `hs_shop::Slicer`.
pub static RELEASE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/release"));

/// The slicer itself, for those that give it to a device.
#[cfg(feature = "pack")]
pub static PACK_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pack"));

/// The slicer for mills, as it is released (`docs/slicer.md`, "The file").
#[cfg(feature = "pack")]
pub static MILL: &[u8] = include_bytes!("../../../web/slicer/releases/1.2/mill.slicer");

/// What reads STEP files, as it is released.
#[cfg(feature = "pack")]
pub static STEP: &[u8] = include_bytes!("../../../web/slicer/releases/1.2/step.slicer");

/// One of the files, compressed with gzip but for the laser's slicer, by its name.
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
        for (name, bytes) in PARTS {
            let first = if name == "laser.slicer" { 4 } else { 0 };
            assert!(bytes[first..].starts_with(&[0x1f, 0x8b]), "{name}");
            assert_eq!(part(name), Some(bytes));
        }
        assert!(part("nothing").is_none());
    }

    /// The engine is kept built: `web/cutter/build.sh` makes it anew.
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

    /// So is the mill's: `web/mill/build.sh`. That it is also in the release, `web/slicer/pack.py
    /// check` says.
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

    /// It is part of the printer's firmware. CI checks that all of that fits; this
    /// says early what has grown.
    #[test]
    fn is_small() {
        let size: usize = PARTS.iter().map(|(_, b)| b.len()).sum();
        assert!(size < 500_000, "{size}");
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
