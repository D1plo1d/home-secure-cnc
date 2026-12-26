// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the web app of a workshop gets from its device when it needs it: every printer that
//! Cura knows and Klipper's settings for some of them (`web/printers`), to set a printer up
//! with, and the table that says which filament a barcode is on (`web/filament`).
//!
//! The slicer itself is not in here, but only which one a firmware was made with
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

const PARTS: [(&str, &[u8]); 7] = [
    part!("printers.json"),
    part!("setup.js"),
    part!("scan.js"),
    part!("cut.js"),
    part!("film.js"),
    part!("klipper.json"),
    part!("filaments.json"),
];

/// The interfaces between the app and a slicer that this app has, by semantic version: of
/// each major version that it still speaks, the newest that it knows. `docs/slicer.md` says
/// when to raise which number.
pub static INTERFACES: &[(u16, u16, u16)] = &[(1, 0, 0)];

/// The release of the slicer that this was made with, for `hs_shop::Slicer`.
pub static RELEASE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/release"));

/// The slicer itself, for those that give it to a device.
#[cfg(feature = "pack")]
pub static PACK_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pack"));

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
        for (name, bytes) in PARTS {
            assert!(bytes.starts_with(&[0x1f, 0x8b]), "{name}");
            assert_eq!(part(name), Some(bytes));
        }
        assert!(part("nothing").is_none());
    }

    /// It is part of the printer's firmware. CI checks that all of that fits; this
    /// says early what has grown.
    #[test]
    fn is_small() {
        let size: usize = PARTS.iter().map(|(_, b)| b.len()).sum();
        assert!(size < 420_000, "{size}");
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
