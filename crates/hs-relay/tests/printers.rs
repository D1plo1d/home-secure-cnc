// SPDX-License-Identifier: AGPL-3.0-or-later

//! Against the servers that are in such printers: a real Moonraker, and a real Mosquitto and
//! vsftpd as Bambu Lab's have them. `tools/printers/run.sh` starts them and then this.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use hs_cnc::{Command, Ended, FEEDS, Fault, Feeds, Reason, State, Trouble};
use hs_relay::Relay;
use hs_relay::sockets::Sockets;
use hs_shop::{Drive, Holds, Reach, Speaks, Way};

static MAKER: &[u8] = include_bytes!("maker.bin");

struct Printer {
    relay: Relay,
    wires: Sockets,
    began: Instant,
    file: Vec<u8>,
    /// Where the filaments of the next come from: this for all of them, but for a few.
    feeds: Feeds,
    printed: PathBuf,
}

fn random(bytes: &mut [u8]) {
    getrandom::fill(bytes).unwrap();
}

fn at(name: &str) -> PathBuf {
    let folder = std::env::var("PRINTERS").expect("tools/printers/run.sh sets it");
    PathBuf::from(folder).join(name)
}

/// G-code of so many layers, with something special after the third.
fn gcode(layers: usize, special: &str) -> Vec<u8> {
    let mut file = String::from("; made up\nM620 S1A\nT1\n");
    for layer in 0..layers {
        file.push_str(&format!(";LAYER:{layer}\n"));
        for i in 0..150 {
            file.push_str(&format!("G1 X{i}.{layer} Y{} E0.0{i}\n", i * 7 % 200));
        }
        if layer == 2 {
            file.push_str(special);
        }
    }
    file.into_bytes()
}

impl Printer {
    fn new(reach: &Reach, printed: PathBuf) -> Self {
        Self::behind(reach, printed, 17125)
    }

    /// `port`: which Moonraker it is.
    fn behind(reach: &Reach, printed: PathBuf, port: u16) -> Self {
        let mut relay = Relay::new(random).believing(MAKER);
        assert!(relay.beyond().is_none());
        assert!(relay.reach(reach));
        let ports = [(8883, 18883), (990, 10990), (7125, port)];
        let wires = Sockets::new("127.0.0.1", &ports);
        Self {
            relay,
            wires,
            began: Instant::now(),
            file: Vec::new(),
            feeds: Feeds {
                from: [2; FEEDS],
                ..Feeds::default()
            },
            printed,
        }
    }

    fn step(&mut self) {
        let now = self.began.elapsed().as_millis() as u64 + 1;
        self.relay.tick(now, &mut self.wires);
        while let Some((at, room)) = self.relay.wants() {
            let at = at as usize;
            let piece = self.file[at..at + room.min(5000)].to_vec();
            assert_eq!(self.relay.feed(at as u32, &piece), piece.len());
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    fn until(&mut self, what: &str, mut is: impl FnMut(&Relay) -> bool) {
        let since = Instant::now();
        while !is(&self.relay) {
            let late = since.elapsed() > Duration::from_secs(30);
            let status = self.relay.status();
            let stands = (
                status.state,
                status.ended,
                status.layer,
                self.relay.beyond(),
            );
            assert!(!late, "never {what}: {stands:?}");
            self.step();
        }
    }

    fn there(&mut self) {
        self.until("there", |r| r.beyond().unwrap().there);
    }

    fn start(&mut self, name: &str, file: Vec<u8>) {
        let _ = fs::remove_file(&self.printed);
        self.relay.called(name, 1000.0);
        let len = file.len() as u32;
        self.file = file;
        self.relay.command(Command::Feeds(self.feeds)).unwrap();
        self.relay.command(Command::Start(len)).unwrap();
        assert!(self.relay.status().job);
    }

    fn over(&mut self) -> Ended {
        self.until("over", |r| !r.status().job);
        self.relay.status().ended.unwrap()
    }

    fn why(&self) -> &str {
        &self.relay.beyond().unwrap().why
    }

    /// The same, with a file whose numbers are those of the printer.
    fn does_nearly_everything(&mut self) {
        self.feeds.from = std::array::from_fn(|i| i as u8);
        self.does_everything();
    }

    /// Everything that is the same whatever it speaks.
    fn does_everything(&mut self) {
        self.there();
        let status = self.relay.status();
        assert_eq!((status.state, status.job), (State::Idle, false));
        assert!(status.heat[0] > 20.0 && status.heat[1] > 20.0);

        // All of a file gets there, as it was.
        let file = gcode(40, "");
        self.start("all-of-it", file.clone());
        self.until("sending", |r| r.beyond().unwrap().sent.unwrap_or(0) > 0);
        self.until("printing", |r| r.status().layer > 0);
        assert_eq!(self.over(), Ended::Done);
        assert!(fs::read(&self.printed).unwrap() == file);
        assert_eq!(self.relay.status().at, file.len() as u32);
        assert!((self.relay.status().fed - 1000.0).abs() < 1.0);

        // The same once more: that it is done from the last time does not count.
        self.start("all-of-it", file);
        self.until("printing", |r| r.status().layer > 0);
        assert_eq!(self.over(), Ended::Done);

        // Pausing, going on, and how fast.
        self.start("waits", gcode(8, ";WAIT\n"));
        self.until("at the third layer", |r| r.status().layer == 3);
        self.relay.command(Command::Pause).unwrap();
        assert_eq!(self.relay.status().state, State::Pausing);
        let waits = State::Waiting(Reason::Asked);
        self.until("paused", |r| r.status().state == waits);
        self.relay.command(Command::Speed(1.24)).unwrap();
        self.until("faster", |r| (r.status().speed - 1.24).abs() < 0.01);
        self.relay.command(Command::Resume).unwrap();
        assert_eq!(self.over(), Ended::Done);

        // Giving it up, and what the printer itself gives up.
        self.start("given-up", gcode(8, ";WAIT\n"));
        self.until("at the third layer", |r| r.status().layer == 3);
        assert!(self.relay.command(Command::Start(1)).is_err());
        self.relay.command(Command::Cancel).unwrap();
        assert_eq!(self.over(), Ended::Cancelled);
        self.start("breaks", gcode(8, ";BREAK\n"));
        assert_eq!(self.over(), Ended::Failed(Trouble::Itself, 0));
        assert!(!self.why().is_empty());

        // Given up while the file is still on its way: nothing is printed.
        self.start("never", gcode(400, ""));
        self.until("sending", |r| r.beyond().unwrap().sent.unwrap_or(0) > 0);
        self.relay.command(Command::Cancel).unwrap();
        assert_eq!(self.relay.status().ended, Some(Ended::Cancelled));
        for _ in 0..200 {
            self.step();
        }
        assert!(!self.relay.beyond().unwrap().busy);
        assert_eq!(self.relay.status().state, State::Idle);

        self.relay.command(Command::Heat(0, 215.0)).unwrap();
        self.until("told to heat", |r| r.status().heat_target[0] == 215.0);
        self.relay.command(Command::Heat(0, 0.0)).unwrap();
        self.until("told to cool", |r| r.status().heat_target[0] == 0.0);
    }

    /// What is in each of its places, and a print that takes two of them.
    #[allow(clippy::type_complexity)]
    fn takes_two_filaments(&mut self, has: &[(&str, u8, Option<(&str, &str)>)]) {
        let places = self.relay.beyond().unwrap().places.clone();
        let found: Vec<_> = places
            .iter()
            .map(|place| {
                let holds = match &place.holds {
                    Holds::This(m) => Some((&m.kind[..], &m.colour[..])),
                    _ => None,
                };
                (&place.name[..], place.at, holds)
            })
            .collect();
        assert_eq!(found, has);
        (self.feeds.from[1], self.feeds.from[3]) = (2, 0);
        self.start("two", gcode(8, "T3\n;WAIT\n"));
        self.until("at the third layer", |r| r.status().layer == 3);
        self.until("from the other", |r| r.status().feed == 0);
        self.relay.command(Command::Pause).unwrap();
        self.until("paused", |r| {
            r.status().state == State::Waiting(Reason::Asked)
        });
        self.relay.command(Command::Resume).unwrap();
        assert_eq!(self.over(), Ended::Done);
    }

    /// The relay goes off in the middle of a print, and the printer goes on.
    fn finds_it_again(&mut self, reach: &Reach) {
        let file = gcode(8, ";WAIT\n");
        self.start("goes-on", file.clone());
        self.until("at the third layer", |r| r.status().layer == 3);
        let mut other = Self::new(reach, self.printed.clone());
        // To somebody who has not started it, it is busy with something else.
        other.there();
        assert!(other.relay.beyond().unwrap().busy);
        assert!(other.relay.command(Command::Start(1)).is_err());
        other.relay.called("goes-on", 1000.0);
        other.relay.find_again(file.len() as u32);
        other.until("found", |r| r.status().layer == 3 && r.status().job);
        other.relay.command(Command::Pause).unwrap();
        other.until("paused", |r| {
            r.status().state == State::Waiting(Reason::Asked)
        });
        other.relay.command(Command::Resume).unwrap();
        assert_eq!(other.over(), Ended::Done);
        assert_eq!(self.over(), Ended::Done);
        // And if it is about something else by then, that is said.
        other.relay.called("long-ago", 1000.0);
        other.relay.find_again(10);
        assert!(matches!(other.over(), Ended::Failed(Trouble::Itself, 0)));
    }
}

fn moonraker() -> Reach {
    Reach {
        speaks: Speaks::Moonraker,
        way: Way::Cable,
        host: String::new(),
        serial: String::new(),
        code: String::new(),
        on_card: false,
    }
}

fn bambu() -> Reach {
    Reach {
        speaks: Speaks::Bambu,
        way: Way::Network,
        host: "127.0.0.1".into(),
        serial: "01P00A000000001".into(),
        code: "12345678".into(),
        on_card: true,
    }
}

#[test]
#[ignore = "needs tools/printers/run.sh"]
fn a_real_moonraker() {
    let reach = moonraker();
    let mut printer = Printer::new(&reach, at("moonraker/printed"));
    printer.does_everything();
    printer.finds_it_again(&reach);
    // Whatever filament the file was sliced for, the third head prints it.
    let heads = || fs::read_to_string(at("moonraker/heads.json")).unwrap();
    assert_eq!(heads().matches(": 2").count(), 16, "{}", heads());
    assert!(heads().contains(r#""used": "2""#));
    printer.takes_two_filaments(&[
        ("Head 1", 0, Some(("PLA", "#ff0000"))),
        ("Head 2", 1, None),
        ("Head 3", 2, Some(("PLA", "#0000ff"))),
        ("Head 4", 3, Some(("", ""))),
    ]);
    assert!(heads().contains(r#""1": 2, "2": 2, "3": 0"#), "{}", heads());
    assert!(heads().contains(r#""used": "0,2""#));
    // Everything off, and on again.
    printer.start("stopped", gcode(8, ";WAIT\n"));
    printer.until("at the third layer", |r| r.status().layer == 3);
    printer.relay.command(Command::Stop).unwrap();
    assert_eq!(printer.over(), Ended::Failed(Trouble::Itself, 0));
    assert_eq!(printer.relay.status().state, State::Stopped(Fault::Pressed));
    printer.relay.command(Command::Clear).unwrap();
    printer.until("on again", |r| r.status().state == State::Idle);
}

/// Klipper has no word for where a filament comes from, so the file's numbers are changed.
#[test]
#[ignore = "needs tools/printers/run.sh"]
fn other_printers_with_klipper() {
    for (name, port, places) in [
        ("heads", 17126, &["Head 1", "Head 2"][..]),
        ("changer", 17127, &["Slot 1", "Slot 2", "Slot 3"]),
    ] {
        let printed = at(&format!("{name}/printed"));
        let mut printer = Printer::behind(&moonraker(), printed.clone(), port);
        printer.there();
        let found = printer.relay.beyond().unwrap().places.clone();
        assert!(found.iter().map(|p| &p.name[..]).eq(places.iter().copied()));
        assert!(found.iter().all(|p| p.holds == Holds::Unsaid && !p.maps));
        printer.does_nearly_everything();
        // Number 1 of the file is in the first, and number 11 in the last.
        let last = places.len() as u8 - 1;
        printer.feeds.from = [0; FEEDS];
        printer.feeds.from[11] = last;
        // Longer than fits in one piece, with lines longer than any command.
        let long = format!("; {}\n", "thumbnail".repeat(700));
        let special = format!("T11\n{long}M104 T11 S210 ; T11\r\nT1\nT11\n");
        let file = gcode(12, &special);
        printer.start("numbered", file.clone());
        printer.until("from the last", |r| r.status().feed == last);
        assert_eq!(printer.over(), Ended::Done);
        assert_eq!(printer.relay.status().at, file.len() as u32);
        let wanted = String::from_utf8(file).unwrap();
        let wanted = wanted
            .replace("\nT1\n", "\nT0\n")
            .replace("\nT11\n", &format!("\nT{last}\n"))
            .replace("M104 T11 S210 ; T11", &format!("M104 T{last} S210 ; T11"));
        assert!(fs::read_to_string(&printed).unwrap() == wanted);
    }
}

#[test]
#[ignore = "needs tools/printers/run.sh"]
fn real_servers_as_bambu_labs_have_them() {
    let reach = bambu();
    let mut printer = Printer::new(&reach, at("bambu/printed"));
    printer.does_everything();
    printer.finds_it_again(&reach);
    // The file prints with its second filament, and that is in the third slot.
    let asked = || fs::read_to_string(at("bambu/printed.json")).unwrap();
    assert!(asked().contains(r#""ams_mapping": [-1, 2]"#), "{}", asked());
    assert!(asked().contains(r#""use_ams": true"#));
    printer.takes_two_filaments(&[
        ("AMS A1", 0, Some(("PLA", "#0000ff"))),
        ("AMS A2", 1, None),
        ("AMS A3", 2, Some(("PLA", "#ffffff"))),
        ("AMS A4", 3, Some(("", ""))),
        ("AMS HT A", 128, Some(("PETG", "#00ff00"))),
        ("Holder", 254, Some(("TPU", ""))),
    ]);
    assert!(
        asked().contains(r#""ams_mapping": [-1, 2, -1, 0]"#),
        "{}",
        asked()
    );
    // The same as the newer ones have it.
    let nothing = r#"{"ams_id": 255, "slot_id": 255}"#;
    let both = format!(
        r#""ams_mapping2": [{nothing}, {{"ams_id": 0, "slot_id": 2}}, {nothing}, {{"ams_id": 0, "slot_id": 0}}]"#
    );
    assert!(asked().contains(&both), "{}", asked());
    // One from an AMS HT, and one from the holder, which a person puts in when it asks for that.
    printer.feeds.from = [254; FEEDS];
    printer.feeds.from[1] = 128;
    printer.start("mixed", gcode(4, "T0\n"));
    printer.until("somebody has to pull or push", |r| {
        matches!(r.status().state, State::Waiting(_)) && r.beyond().unwrap().says.contains("Push")
    });
    printer.until("and look", |r| r.beyond().unwrap().says.contains("Look"));
    printer.relay.command(Command::Resume).unwrap();
    assert_eq!(printer.over(), Ended::Done);
    assert!(asked().contains(r#""use_ams": true"#));
    assert!(asked().contains(r#""ams_mapping": [-1, 128]"#));
    let both = r#""ams_mapping2": [{"ams_id": 255, "slot_id": 0}, {"ams_id": 128, "slot_id": 0}]"#;
    assert!(asked().contains(both), "{}", asked());
    // From the holder alone.
    printer.feeds.from = [254; FEEDS];
    printer.start("held", gcode(3, ""));
    assert_eq!(printer.over(), Ended::Done);
    assert!(asked().contains(r#""use_ams": false"#), "{}", asked());
    printer.start("without-developer-mode", gcode(3, ""));
    assert_eq!(printer.over(), Ended::Failed(Trouble::Itself, 0));
    assert!(printer.why().contains("Developer Mode"));
}

#[test]
#[ignore = "needs tools/printers/run.sh"]
fn whoever_is_not_that_printer_is_not_told_the_code() {
    let is_said = |reach: &Reach, says: &str| {
        let mut printer = Printer::new(reach, at("none"));
        printer.until(says, |r| r.beyond().unwrap().says.contains(says));
        assert!(!printer.relay.beyond().unwrap().there);
        assert!(printer.relay.command(Command::Start(1)).is_err());
        printer
    };
    is_said(
        &Reach {
            serial: "01P00A000000002".into(),
            ..bambu()
        },
        "another serial number",
    );
    is_said(
        &Reach {
            code: "87654321".into(),
            ..bambu()
        },
        "does not accept the access code",
    );
    is_said(
        &Reach {
            host: "127.0.0.9".into(),
            ..bambu()
        },
        "Nothing answers",
    );
    // Without the tests' maker, only Bambu Lab's own are believed.
    let mut relay = Relay::new(random);
    relay.reach(&bambu());
    let mut printer = Printer::new(&bambu(), at("none"));
    printer.relay = relay;
    printer.until("a stranger", |r| {
        r.beyond().unwrap().says.contains("Bambu Lab")
    });
}
