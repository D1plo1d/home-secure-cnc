// SPDX-License-Identifier: AGPL-3.0-or-later

//! Printers that keep their maker's firmware. This device moves nothing of theirs: it gives
//! them files and says when to print them, the way their maker lets others do that. In the
//! queue they are machines like any other; `docs/relay.md`.

use crate::{Can, Shape, StationConfig};
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use hs_cnc::{Kind, Tools, Why, Wrong, setting};

/// What such a printer understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaks {
    /// Moonraker, which goes with Klipper: the Snapmaker U1, and many others.
    Moonraker,
    /// What Bambu Lab's printers let others say in Developer Mode.
    Bambu,
    /// What Prusa's say to a server that their owner has in place of Prusa Connect. They come
    /// to it by themselves.
    Prusa,
}

/// Which way there is to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// It is plugged into this device, and on no other network.
    Cable,
    /// It is on the same network as everything else, and open to that.
    Network,
}

/// Where a printer that keeps its own firmware is, and how it is spoken to: the section
/// `[relay]` of its settings, which is all that there is of them but for how large it is.
#[derive(Clone, PartialEq, Eq)]
pub struct Reach {
    /// `speaks`: `moonraker`, `bambu` or `prusa`.
    pub speaks: Speaks,
    /// `way`: `cable` or `network`.
    pub way: Way,
    /// `host`: its address, or its name on the network. Nothing on a cable. For one of Prusa's
    /// it is this device's address, as the printer has been told it.
    pub host: String,
    /// `serial`: of Bambu Lab's, its serial number.
    pub serial: String,
    /// `code`: what it wants to hear before it obeys. The access code of Bambu Lab's; for
    /// Moonraker its API key, if it asks for one. What one of Prusa's says so that this device
    /// knows it.
    pub code: String,
    /// `slot`: where the filament that is on comes from. Of Bambu Lab's: 0 for the holder at
    /// the back, or a place in an AMS, from 1 on. Of Snapmaker's with several heads: which
    /// head, from 1 on, or 0 for whichever the file says. So it is with Prusa's INDX.
    pub slot: u8,
    /// `files`: whether one of Bambu Lab's knows a file that it was sent by where its card is
    /// (`card`), as the older ones want it, or by how it came (`ftp`).
    pub on_card: bool,
    /// `port`: where one of Prusa's comes to this device.
    pub port: u16,
    /// `key` and `certificate`: how this device shows one of Prusa's that it is the right one.
    /// The printer has the certificate too. Neither is there until this device's address is
    /// known, which is in it.
    pub key: Vec<u8>,
    /// See `key`.
    pub certificate: Vec<u8>,
}

impl fmt::Debug for Reach {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Neither the code nor the key.
        f.debug_struct("Reach")
            .field("speaks", &self.speaks)
            .field("way", &self.way)
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

const SECTION: &str = "relay";

fn wrong(key: &'static str, why: Why) -> Wrong {
    Wrong {
        section: SECTION,
        key,
        why,
    }
}

/// Whether settings are of such a printer.
pub(crate) fn is(settings: &str) -> bool {
    setting(settings, SECTION, "speaks").is_some()
}

/// As much of a word as may go into what is said to a printer.
fn plain(word: &str, most: usize) -> bool {
    let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    word.len() <= most && word.chars().all(fine)
}

/// The bytes that hexadecimal digits stand for.
fn bytes(text: &str) -> Option<Vec<u8>> {
    let digit = |b: &u8| (*b as char).to_digit(16).map(|d| d as u8);
    text.as_bytes()
        .chunks(2)
        .map(|pair| match pair {
            [high, low] => Some(digit(high)? << 4 | digit(low)?),
            _ => None,
        })
        .collect()
}

/// How a printer of which only that is known stands, for whoever has to do with it. It has a
/// firmware that sees to everything else.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Beyond {
    /// It answers.
    pub there: bool,
    /// It has not been heard of since this began.
    pub never: bool,
    /// How much of the file has gone to it, in bytes, while that is still going on.
    pub sent: Option<u32>,
    /// It is busy with something that is not from here.
    pub busy: bool,
    /// What it says is wrong, or what is in the way of reaching it, in words.
    pub says: String,
    /// What was wrong with the last job from here, if it said so.
    pub why: String,
    /// This device's address, as long as a printer that has to come to it has not found it.
    pub here: String,
}

impl Reach {
    fn read(settings: &str) -> Result<Self, Wrong> {
        let get = |key: &'static str| setting(settings, SECTION, key).unwrap_or("");
        let speaks = match get("speaks") {
            "moonraker" => Speaks::Moonraker,
            "bambu" => Speaks::Bambu,
            "prusa" => Speaks::Prusa,
            _ => return Err(wrong("speaks", Why::Unsupported)),
        };
        let way = match get("way") {
            "cable" if speaks == Speaks::Moonraker => Way::Cable,
            "network" => Way::Network,
            "" => return Err(wrong("way", Why::Missing)),
            _ => return Err(wrong("way", Why::Unsupported)),
        };
        let word = |key: &'static str, needed: bool, most: usize| {
            let word = get(key);
            match word {
                "" if needed => Err(wrong(key, Why::Missing)),
                word if !plain(word, most) => Err(wrong(key, Why::Unsupported)),
                word => Ok(String::from(word)),
            }
        };
        let (is_bambu, is_prusa) = (speaks == Speaks::Bambu, speaks == Speaks::Prusa);
        let secret = |key: &'static str, len: core::ops::RangeInclusive<usize>, needed: bool| {
            let found = bytes(get(key)).ok_or(wrong(key, Why::Unsupported))?;
            match found.len() {
                0 if needed => Err(wrong(key, Why::Missing)),
                0 => Ok(found),
                n if len.contains(&n) => Ok(found),
                _ => Err(wrong(key, Why::Unsupported)),
            }
        };
        let port = match get("port") {
            "" if is_prusa => return Err(wrong("port", Why::Missing)),
            "" => 0,
            port => port
                .parse()
                .ok()
                // The lower ones are for what is known by them.
                .filter(|port| *port >= 1024)
                .ok_or(wrong("port", Why::Number))?,
        };
        let slot = match get("slot") {
            "" => 0,
            slot => slot
                .parse()
                .ok()
                .filter(|slot| *slot <= 16)
                .ok_or(wrong("slot", Why::Number))?,
        };
        Ok(Self {
            speaks,
            way,
            host: word("host", way == Way::Network && !is_prusa, 253)?,
            serial: word("serial", is_bambu, 32)?,
            code: word("code", is_bambu || is_prusa, 64)?,
            slot,
            on_card: match get("files") {
                "card" => true,
                "ftp" => false,
                _ if !is_bambu => false,
                "" => return Err(wrong("files", Why::Missing)),
                _ => return Err(wrong("files", Why::Unsupported)),
            },
            port,
            key: secret("key", 32..=32, !get("certificate").is_empty())?,
            certificate: secret("certificate", 64..=1000, false)?,
        })
    }
}

/// A machine that a person describes like this, for [`StationConfig::read`].
pub(crate) fn read(
    name: String,
    model: String,
    cura: String,
    slicing: String,
    settings: String,
    finest: u16,
) -> Result<StationConfig, Wrong> {
    let reach = Reach::read(&settings)?;
    let numbers = |key: &'static str, count: usize| {
        let text = setting(&settings, SECTION, key).ok_or(wrong(key, Why::Missing))?;
        let all: Option<Vec<f32>> = text.split(',').map(|n| n.trim().parse().ok()).collect();
        all.filter(|all| all.len() == count && all.iter().all(|n| *n > 0.0 && *n <= 2000.0))
            .ok_or(wrong(key, Why::Number))
    };
    let size = numbers("size", 3)?;
    let nozzle = numbers("nozzle_diameter", 1)?[0];
    let can = Can {
        tools: Tools::only(Kind::Printer),
        model,
        min: [0.0; 3],
        max: [size[0], size[1], size[2]],
        shape: Shape::Square,
        finest,
        nozzle: (nozzle * 1000.0 + 0.5) as u16,
        heat: Can::ITS_OWN,
        spindle: 0.0,
        scale: 0.0,
        eyes: 0,
    };
    Ok(StationConfig {
        name,
        can,
        cura,
        way: 0.0,
        laser: None,
        corner: [None; 3],
        levels: false,
        turns: false,
        bed: None,
        unchecked: false,
        unmeasured: false,
        things: Vec::new(),
        boards: Vec::new(),
        screws: (Vec::new(), 0.0),
        slicing,
        reach: Some(reach),
        settings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    const U1: &str =
        "[relay]\nspeaks: moonraker\nway: cable\nsize: 270, 270, 270\nnozzle_diameter: 0.4\n";
    const P1S: &str = "[relay]\nspeaks: bambu\nway: network\nhost: 192.168.1.40\nserial: 01P00A000000001\ncode: 12345678\nslot: 2\nfiles: card\nsize: 256, 256, 256\nnozzle_diameter: 0.4\n";

    const L: &str = "[relay]\nspeaks: prusa\nway: network\nport: 23456\ncode: Tq7ZfB2xKm9LpR4sVw6Y\nslot: 8\nsize: 300, 275, 330\nnozzle_diameter: 0.4\n";

    fn config(settings: &str) -> Result<StationConfig, Wrong> {
        let text = |text: &str| text.to_string();
        StationConfig::read(text("It"), text("M"), text(""), text(""), text(settings))
    }

    #[test]
    fn it_is_a_machine_like_any_other() {
        let u1 = config(U1).unwrap();
        assert_eq!(u1.can.max, [270.0; 3]);
        assert_eq!((u1.can.nozzle, u1.unchecked), (400, false));
        let reach = u1.reach.unwrap();
        assert_eq!((reach.speaks, reach.way), (Speaks::Moonraker, Way::Cable));
        let p1s = config(P1S).unwrap();
        assert!(p1s.can.sees_to_itself());
        let reach = p1s.reach.unwrap();
        assert_eq!((reach.slot, reach.way), (2, Way::Network));
        assert!(reach.on_card);
        assert!(!alloc::format!("{reach:?}").contains("12345678"));
    }

    #[test]
    fn one_of_prusas_is_told_later_where_this_device_is() {
        let reach = config(L).unwrap().reach.unwrap();
        assert_eq!((reach.port, reach.slot), (23456, 8));
        assert!(reach.host.is_empty() && reach.certificate.is_empty());
        let (key, certificate) = ("0a".repeat(32), "fF".repeat(300));
        let all = alloc::format!("{L}host: 10.0.0.7\nkey: {key}\ncertificate: {certificate}\n");
        let reach = config(&all).unwrap().reach.unwrap();
        assert_eq!((reach.key.len(), reach.certificate[0]), (32, 255));
        let said = alloc::format!("{reach:?}");
        assert!(!said.contains("Tq7") && !said.contains("10, 10"));
        for (was, now, key, why) in [
            ("port: 23456\n", "", "port", Why::Missing),
            ("port: 23456", "port: 443", "port", Why::Number),
            ("network", "cable", "way", Why::Unsupported),
            ("code: Tq7ZfB2xKm9LpR4sVw6Y\n", "", "code", Why::Missing),
            (&*key, "0a", "key", Why::Unsupported),
            ("key: 0a", "k: 0a", "key", Why::Missing),
            (
                "certificate: f",
                "certificate: x",
                "certificate",
                Why::Unsupported,
            ),
        ] {
            let found = config(&all.replace(was, now)).unwrap_err();
            assert_eq!((found.key, found.why), (key, why), "{was}");
        }
    }

    #[test]
    fn what_is_missing_is_asked_for() {
        for (settings, without, key, why) in [
            (P1S, "code: 12345678\n", "code", Why::Missing),
            (P1S, "serial: 01P00A000000001\n", "serial", Why::Missing),
            (P1S, "host: 192.168.1.40\n", "host", Why::Missing),
            (P1S, "way: network\n", "way", Why::Missing),
            (P1S, "files: card\n", "files", Why::Missing),
            (P1S, "size: 256, 256, 256\n", "size", Why::Missing),
            (
                U1,
                "nozzle_diameter: 0.4\n",
                "nozzle_diameter",
                Why::Missing,
            ),
        ] {
            let found = config(&settings.replace(without, "")).unwrap_err();
            assert_eq!((found.key, found.why), (key, why));
        }
        for (settings, was, now, key) in [
            // None of them can have a network adapter plugged in.
            (P1S, "way: network", "way: cable", "way"),
            (P1S, "slot: 2", "slot: 17", "slot"),
            (U1, "270, 270, 270", "270, 270", "size"),
            (
                U1,
                "speaks: moonraker",
                "speaks: moonraker\nslot: x",
                "slot",
            ),
            // Nothing that would end a line of what is said to a printer.
            (P1S, "12345678", "1234 5678", "code"),
            (P1S, "192.168.1.40", "a/b", "host"),
        ] {
            let found = config(&settings.replace(was, now)).unwrap_err();
            assert_eq!(found.key, key);
        }
    }
}
