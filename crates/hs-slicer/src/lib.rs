// SPDX-License-Identifier: GPL-3.0-or-later

//! The slicer for the web app of a workshop, as files for a device to serve:
//! Cura, ported to WebAssembly in <https://github.com/D1plo1d/cura-wasm>, and the
//! screen where a model is prepared (`web/slicer`).
//!
//! It is about 600 kB, so the app only fetches it once somebody has a model to
//! slice. `HS_PRINTERS` says at build time which printers' settings are in it.

#![no_std]
#![forbid(unsafe_code)]

include!(concat!(env!("OUT_DIR"), "/printers.rs"));

macro_rules! part {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".gz")) as &[u8],
        )
    };
}

const PARTS: [(&str, &[u8]); 5] = [
    part!("app.js"),
    part!("worker.js"),
    part!("cura.wasm"),
    part!("base.json"),
    part!("materials.json"),
];

/// One of the slicer's files, compressed with gzip: `app.js`, `worker.js`,
/// `cura.wasm`, `base.json`, `materials.json`, or `printer/` and Cura's name for
/// a printer.
pub fn part(name: &str) -> Option<&'static [u8]> {
    let (list, name): (&[(&str, &'static [u8])], _) = match name.strip_prefix("printer/") {
        Some(name) => (PRINTERS, name),
        None => (&PARTS, name),
    };
    list.iter()
        .find(|(n, _)| *n == name)
        .map(|(_, bytes)| *bytes)
}

/// Whether the settings of a printer are here, by Cura's name for it.
pub const fn knows(name: &str) -> bool {
    let mut i = 0;
    while i < NAMES.len() {
        let (a, b) = (NAMES[i].as_bytes(), name.as_bytes());
        let mut same = a.len() == b.len();
        let mut k = 0;
        while same && k < a.len() {
            same = a[k] == b[k];
            k += 1;
        }
        if same {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_what_the_app_asks_for() {
        for name in [
            "app.js",
            "worker.js",
            "cura.wasm",
            "base.json",
            "materials.json",
        ] {
            assert!(
                part(name).is_some_and(|b| b.starts_with(&[0x1f, 0x8b])),
                "{name}"
            );
        }
        assert!(part("printer/custom").is_some() && part("printer/none").is_none());
        assert!(part("nothing").is_none());
        assert!(knows("custom") && !knows("custo") && !knows(""));
    }

    /// The firmware has an app slot of 2.5 MB, and most of it is spoken for. CI
    /// checks that all of it fits; this says early what has grown.
    #[test]
    fn is_small() {
        let size: usize = PARTS.iter().chain(PRINTERS).map(|(_, b)| b.len()).sum();
        assert!(size < 640_000, "{size}");
    }
}
