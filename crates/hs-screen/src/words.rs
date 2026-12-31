// SPDX-License-Identifier: AGPL-3.0-or-later

//! The app's words, where the screen has to say the same (`web/shop-app/app.js`).

use crate::panel::Setup;
use crate::scene::Colour;
use alloc::format;
use alloc::string::String;
use hs_cnc::{
    BED, BEHIND_LOST, BEHIND_UNKNOWN, BoardFault, CHIP, Fault, HEAD_BLIND, HEAD_FAULT, HEAD_LOST,
    HeatFault, NOZZLE, Status, Trouble,
};
use hs_shop::{Material, Roll, Shape, StationConfig};

/// The colours that filament is said to have.
pub const COLOURS: [(&str, &str); 12] = [
    ("#ffffff", "white"),
    ("#1a1a1a", "black"),
    ("#8d9299", "grey"),
    ("#c8372d", "red"),
    ("#e8782a", "orange"),
    ("#ecc531", "yellow"),
    ("#3f9b57", "green"),
    ("#2f6fc4", "blue"),
    ("#7a4fb3", "purple"),
    ("#e58fb1", "pink"),
    ("#8a5a34", "brown"),
    ("#cfe3ea", "clear"),
];

pub const KINDS: [&str; 7] = ["PLA", "PETG", "ABS", "ASA", "TPU", "PA", "PC"];

pub fn colour(hex: &str) -> Option<Colour> {
    let hex = hex.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let all = u32::from_str_radix(hex, 16).ok()?;
    let [_, r, g, b] = all.to_be_bytes();
    Some(Colour(r, g, b))
}

/// What people call a colour: the nearest, but what has none is black, grey or white, however
/// close brown may be.
fn colour_name(hex: &str) -> &'static str {
    let Some(mine) = colour(hex) else { return "" };
    if let Some((_, name)) = COLOURS.iter().find(|(it, _)| it.eq_ignore_ascii_case(hex)) {
        return name;
    }
    let parts = |Colour(r, g, b)| [r, g, b].map(i32::from);
    let mine = parts(mine);
    let bright = mine.iter().max().copied().unwrap_or(0);
    let dark = mine.iter().min().copied().unwrap_or(0);
    if bright - dark < 24 {
        return match bright {
            ..90 => "black",
            216.. => "white",
            _ => "grey",
        };
    }
    let far = |hex: &str| {
        let it = colour(hex).map_or([0; 3], parts);
        (0..3).map(|i| (it[i] - mine[i]).pow(2)).sum::<i32>()
    };
    let nearest = COLOURS.iter().min_by_key(|(hex, _)| far(hex));
    nearest.map_or("", |(_, name)| name)
}

/// `black PLA`, or `silk black PLA`.
pub fn material(it: &Material) -> String {
    let mut words = String::new();
    for word in [&it.finish, colour_name(&it.colour)] {
        if !word.is_empty() {
            words += word;
            words.push(' ');
        }
    }
    words + &it.kind
}

/// How much filament so many millimetres are, by what a metre of it weighs in grams.
pub fn amount(mm: f32, weight: f32) -> String {
    let grams = mm / 1000.0 * weight;
    let whole = |v: f32| (v + 0.5) as u32;
    if weight <= 0.0 {
        format!("{} m", whole(mm / 1000.0))
    } else if grams >= 995.0 {
        let tens = whole(grams / 10.0);
        format!("{}.{:02} kg", tens / 100, tens % 100)
    } else if grams >= 100.0 {
        format!("{} g", 10 * whole(grams / 10.0))
    } else {
        format!("{} g", whole(grams))
    }
}

/// `about 310 g left`, or nothing if that is not known.
pub fn left(roll: &Roll) -> Option<String> {
    let left = roll.left?;
    Some(format!("about {} left", amount(left, roll.size.weight)))
}

pub fn duration(seconds: f32) -> String {
    let minutes = ((seconds / 60.0 + 0.5) as u32).max(1);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours @ ..24, minutes @ 1..) => format!("{hours} h {minutes} min"),
        (hours, _) => format!("{hours} h"),
    }
}

/// `210`, or `180 → 210` on the way there.
pub fn heat(now: f32, to: f32) -> String {
    let whole = |v: f32| (v + 0.5).max(0.0) as u32;
    let far = (to - now).max(now - to) > 3.0;
    match to > 0.0 && far {
        true => format!("{} → {}", whole(now), whole(to)),
        false => format!("{}", whole(now)),
    }
}

/// Where a person pushes a machine that has no switches at the ends of some of its axes.
pub fn place(corner: [Option<bool>; 3]) -> String {
    let end = |i: usize, low, high| corner[i].map(|is_high| if is_high { high } else { low });
    let x: Option<&str> = end(0, "left", "right");
    let y: Option<&str> = end(1, "front", "back");
    let push = match (x, y) {
        (Some(x), Some(y)) => format!("push the head to the {y} {x} corner"),
        (Some(end), None) | (None, Some(end)) => format!("push the head all the way to the {end}"),
        (None, None) => String::new(),
    };
    let and = if push.is_empty() || corner[2].is_none() {
        ""
    } else {
        ", and "
    };
    let turn = end(2, "turn Z down to 0", "turn Z all the way up").unwrap_or_default();
    format!("By hand, {push}{and}{turn}. Its motors are off until you say that it is there.")
}

/// Why everything is off, and what to do about it.
pub fn stopped(fault: Fault, config: &StationConfig) -> (String, &'static str) {
    let heater = |which: usize| match which {
        NOZZLE => "nozzle",
        BED => "bed",
        CHIP => "printer's own",
        _ => "extra",
    };
    let loose = "Everything is off. The heater or its sensor may have come loose.";
    match fault {
        Fault::Pressed => (
            "Stopped".into(),
            "Everything is off. Make sure that it is safe before going on.",
        ),
        Fault::Heat(which, HeatFault::Sensor) => (
            format!("The {} sensor is not reading", heater(which)),
            "Everything is off. Switch the machine off at the wall and check the sensor's wire.",
        ),
        Fault::Heat(which, HeatFault::TooHot) => (
            format!("The {} got too hot", heater(which)),
            "Everything is off. It was hotter than allowed, or its sensor is shorted.",
        ),
        Fault::Heat(which, HeatFault::NotHeating) => (
            format!("The {} is not getting hotter", heater(which)),
            loose,
        ),
        Fault::Heat(which, HeatFault::LosingHeat) => {
            (format!("The {} lost its heat", heater(which)), loose)
        }
        Fault::Switch(2) if config.levels && !matches!(config.can.shape, Shape::Round(_)) => (
            "It did not find the bed".into(),
            "Check that nothing is in the way and that the probe feels the bed.",
        ),
        Fault::Switch(which) | Fault::Phase(which) => {
            let round = matches!(config.can.shape, Shape::Round(_));
            let names = match round {
                true => ["The left tower", "The right tower", "The back tower"],
                false => ["X", "Y", "Z"],
            };
            let name = names.get(which).unwrap_or(&"An axis");
            match fault {
                Fault::Phase(_) => (
                    format!("{name}: its switch closed at the wrong place"),
                    "It may be loose, or have been moved. If it is where it belongs, find its phase out anew.",
                ),
                _ => (
                    format!("{name} did not find its switch"),
                    "Check that nothing is in the way and that the switch clicks.",
                ),
            }
        }
        Fault::Board(_, fault) => {
            let off = "Everything is off. Check the cables to the printer's own boards.";
            match fault {
                BoardFault::Lost => ("A board does not answer".into(), off),
                BoardFault::Sensor => (
                    "A sensor is not reading".into(),
                    "Everything is off. Switch the machine off at the wall and check the sensors' wires.",
                ),
                BoardFault::Late => ("A board was told too late".into(), off),
                BoardFault::Stopped => ("A board stopped".into(), off),
                BoardFault::Program => (
                    "A board's Klipper does not suit".into(),
                    "Flash the board with a current Klipper, and check its pins.",
                ),
                BoardFault::Driver => (
                    "A motor's driver does not answer".into(),
                    "Everything is off. Check the drivers on the printer's own boards.",
                ),
                BoardFault::Behind(BEHIND_UNKNOWN) => (
                    "The bed's own board waits".into(),
                    "Put the file of the Prusa firmware that this printer had last on the card, as PRUSA/FIRMWARE.BBF, \
                     and switch the printer off and on.",
                ),
                BoardFault::Behind(BEHIND_LOST) => (
                    "The chamber's board does not answer".into(),
                    "Everything is off. Switch the printer off at the wall and check the cable to that board.",
                ),
                BoardFault::Behind(HEAD_LOST) => (
                    "The print head does not answer".into(),
                    "Everything is off. Switch the printer off at the wall and check the cable to the head.",
                ),
                BoardFault::Behind(HEAD_BLIND) => (
                    "The head does not see how hot the nozzle is".into(),
                    "Everything is off. Let it cool down. Look whether the nozzle sits right and its sensor is clean.",
                ),
                BoardFault::Behind(HEAD_FAULT..=79) => (
                    "The print head says that something is wrong".into(),
                    "Everything is off. The app says what it is.",
                ),
                BoardFault::Behind(_) => (
                    "The bed's own board says that something is wrong".into(),
                    "Everything is off. Switch the printer off at the wall. The app says what it is.",
                ),
                BoardFault::Cell => (
                    "The nozzle's load cell is not right".into(),
                    "Everything is off. Check that nothing pushes on the nozzle, and the cell's cable.",
                ),
            }
        }
        Fault::Door => (
            "The door was opened".into(),
            "Everything is off, as something moved. Shut it, and start again.",
        ),
        Fault::Pin => (
            "The probe's pin does not move".into(),
            "Everything is off. Look whether something is in its way, and at its cable.",
        ),
        Fault::Crashed => (
            "The head ran into something".into(),
            "Everything is off. Take away what is in its way, and start the print again.",
        ),
        Fault::Motion => (
            "The motors could not keep up".into(),
            "Everything is off. This is a fault in the software: please report it.",
        ),
    }
}

/// What it does while it moves by itself to find something out.
pub fn homes(status: &Status) -> &'static str {
    match status.shakes {
        Some(_) => "Finding out how it shakes",
        None => "Finding its place",
    }
}

pub fn trouble(trouble: Trouble) -> &'static str {
    match trouble {
        Trouble::Unreadable => "a line of the file could not be read",
        Trouble::OutOfBounds => "the file goes outside the machine",
        Trouble::NotHomed => "the file moves before homing",
        Trouble::Cold => "the file pushes filament through a cold nozzle",
        Trouble::TooHot => "the file wants more heat than allowed",
        Trouble::CannotDo => "the file asks for something this machine cannot do",
        Trouble::NoTouch => "the probe touched nothing",
        Trouble::Pressed => "something pushed the probe before it went down",
        Trouble::Pin => "the probe's pin does not move",
        Trouble::TooFast => "Z would have to go faster than max_z_accel and max_z_velocity allow",
        Trouble::Fades => "the bed is too uneven for fade_end or fade_target",
        Trouble::TooMuch => "it pushes more filament at once than the settings allow",
        Trouble::Unsteady => "the probe is not steady",
        Trouble::Uneven => "the bed's screws need a turn",
        Trouble::Askew => "the motors that lift it could not put it straight",
        Trouble::Macro => "a macro went wrong",
        Trouble::NoShake => "the accelerometer says nothing",
        Trouble::Useless => "nothing evens this motor out",
        Trouble::Itself => "the printer gave it up",
        Trouble::Nozzle => "the nozzle came off",
    }
}

/// Why something that was pressed is not done.
pub fn refusal(why: &str) -> &'static str {
    match why {
        "no filament" => "There is no filament in it: put some in first",
        "busy" => "Not while it is doing something else",
        "unfinished" => "Say first whether the print goes on",
        "not homed" => "It has to find its place first",
        "cold" => "The nozzle is too cold",
        "too hot" => "That is hotter than allowed",
        "queue full" => "The queue is full: remove something in the app first",
        "no card" => "The SD card is not in",
        "not measured" => "It has to be measured in the app first",
        "lid open" => "It is open: shut the lid or the door first",
        "not cooled" => "It is not cooled: look at the chiller",
        "out of bounds" => "From this zero it does not fit: set it elsewhere",
        "gone" => "It is not known any more",
        _ => "That cannot be done now",
    }
}

/// How setting it up goes, and what a person does about it.
pub fn setting_up(stands: Setup) -> (&'static str, &'static str) {
    match stands {
        Setup::Waiting => ("Set me up", "Scan this with your phone's camera."),
        Setup::Hearing => ("I hear your phone", "Keep it close until the music ends."),
        Setup::Joining => ("Joining the Wi-Fi", "This takes a moment."),
        Setup::WrongPassword => ("Wrong Wi-Fi password", "Try again on your phone."),
        Setup::NoNetwork => ("No such Wi-Fi here", "Check its name on your phone."),
        Setup::TooQuiet => ("I could not hear that", "Turn your phone up and try again."),
        Setup::NotMine => (
            "That was for another device",
            "Scan the code on this screen.",
        ),
    }
}

/// How thick a sheet of paper is, in millimetres, as in the app.
pub(crate) const SHEET: f32 = 0.1;

/// Whether a heater is still to get as hot as it should be.
pub(crate) fn warms(status: &Status) -> bool {
    let both = status.heat.iter().zip(&status.heat_target);
    both.into_iter().any(|(now, to)| *to > now + 3.0)
}
