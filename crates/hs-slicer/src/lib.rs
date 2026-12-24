// SPDX-License-Identifier: AGPL-3.0-or-later

//! The slicer for the web app of a workshop, as files for a device to serve:
//! Cura, ported to WebAssembly in <https://github.com/D1plo1d/cura-wasm>, and the
//! screen where a model is prepared (`web/slicer`).
//!
//! So are the settings of every printer that Cura knows, and Klipper's for some of
//! them (`web/printers`), to set a printer up with; and the table that says which
//! filament a barcode is on (`web/filament`).
//!
//! That is 0.4 MB, so the app fetches each only when it is needed. What the slicer itself
//! starts from is larger, and one file (`web/slicer/cura/slicer.pack`), which a device
//! keeps on its card, or gets from another ([`PACK`]). It is not in the firmware.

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

const PARTS: [(&str, &[u8]); 6] = [
    part!("app.js"),
    part!("printers.json"),
    part!("setup.js"),
    part!("scan.js"),
    part!("klipper.json"),
    part!("filaments.json"),
];

/// What devices call the slicer: the reference of a file in Home Secure's DHT.
pub const PACK: [u8; 68] = include!(concat!(env!("OUT_DIR"), "/pack.rs"));

/// The slicer itself, for those that give it to a device.
#[cfg(feature = "pack")]
pub static PACK_BYTES: &[u8] = include_bytes!("../../../web/slicer/cura/slicer.pack");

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
        assert!(size < 450_000, "{size}");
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
