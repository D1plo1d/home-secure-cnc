// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a board understands. Each says so itself: Klipper gives every one a list of what can be
//! said to it and what it says, and the numbers for those, which differ from one to the next.
//!
//! The list takes memory to unpack, so this is for the core with the network. What comes out,
//! [`Words`], needs none.

use alloc::string::String;
use alloc::vec::Vec;
use hs_cnc::{HEAD_PINS, HeadConfig};

/// What can be meant by a part of something that is said, by its name.
macro_rules! parts {
    ($($part:ident $name:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Part { $($part,)* }
        const PARTS: &[(&str, Part)] = &[$(($name, Part::$part),)*];
    };
}

parts! {
    Oid "oid", Count "count", Crc "crc", StepPin "step_pin", DirPin "dir_pin",
    Invert "invert_step", Pulse "step_pulse_ticks", Interval "interval", Add "add", Dir "dir",
    Clock "clock", Pin "pin", Value "value", Default "default_value", Longest "max_duration",
    Cycle "cycle_ticks", On "on_ticks", Sample "sample_ticks", Samples "sample_count",
    Rest "rest_ticks", Bytes "bytes_per_report", Least "min_value", Most "max_value",
    Checks "range_check_count", Pull "pull_up", Wanted "pin_value", Sync "trsync_oid",
    Reason "trigger_reason", From "report_clock", Every "report_ticks", Expired "expire_reason",
    Rx "rx_pin", Tx "tx_pin", Bit "bit_time", Write "write", Read "read",
    IsConfig "is_config", IsShutdown "is_shutdown", Moves "move_count", Next "next_clock",
    Values "values", Why "static_string_id", CanTrigger "can_trigger", Homing "homing",
    Offset "offset", Data "data",
}

/// How many parts something has at most.
const MOST: usize = 9;

/// What can be said, and heard.
macro_rules! lists {
    ($(#[$doc:meta])* $list:ident $all:ident $count:ident: $($word:ident $name:literal,)*) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $list { $($word,)* }
        const $all: &[&str] = &[$($name,)*];
        const $count: usize = $all.len();
    };
}

lists! {
    /// What is said to a board.
    Say SAYS SAY_COUNT:
    Oids "allocate_oids", GetConfig "get_config", Finalize "finalize_config",
    GetClock "get_clock", Reset "reset", ConfigStepper "config_stepper", Steps "queue_step",
    Dir "set_next_step_dir", From "reset_step_clock", ConfigOut "config_digital_out",
    Cycle "set_digital_out_pwm_cycle", Power "queue_digital_out", Set "update_digital_out",
    ConfigAnalog "config_analog_in", Analog "query_analog_in", ConfigSwitch "config_endstop",
    Watch "endstop_home", AskSwitch "endstop_query_state", ConfigSync "config_trsync",
    Sync "trsync_start", ConfigUart "config_tmcuart", Uart "tmcuart_send",
}

lists! {
    /// What a board says.
    Hear HEARS HEAR_COUNT:
    Config "config", Clock "clock", Shutdown "shutdown", IsShutdown "is_shutdown",
    Analog "analog_in_state", Switch "endstop_state", Synced "trsync_state",
    Uart "tmcuart_response",
}

/// How one of them is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    pub id: i32,
    /// Its parts, in order, and whether each is bytes. `None` for one that is not known.
    pub parts: [Option<(Option<Part>, bool)>; MOST],
}

/// Why a board has stopped by itself, as far as anybody wants to know.
const WHYS: [&[&str]; 2] = [
    &["ADC out of range"],
    &[
        "Timer too close",
        "Rescheduled timer in the past",
        "Missed scheduling of next digital out event",
        "Stepper too far in past",
    ],
];

/// What one board understands, and where on it everything is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Words {
    pub(crate) says: [Option<Form>; SAY_COUNT],
    pub(crate) hears: [Option<Form>; HEAR_COUNT],
    /// The numbers of [`HeadConfig::pins`].
    pub(crate) pins: [Option<u32>; HEAD_PINS],
    /// Ticks a second.
    pub(crate) speed: f32,
    /// What its converter reads at most.
    pub(crate) analog: u32,
    /// Bytes that it has room for.
    pub(crate) window: u32,
    /// The sensor read what it never should; something came too late.
    pub(crate) whys: [[Option<u32>; 4]; 2],
}

/// Reads JSON as Klipper writes it. Whatever is not asked for is passed over.
struct Json<'a> {
    text: &'a [u8],
    at: usize,
    deep: u32,
}

/// What there may be.
#[derive(Debug, PartialEq)]
enum Is {
    Number(f64),
    Text(String),
    List(Vec<f64>),
    Other,
}

impl Json<'_> {
    fn skip(&mut self) -> Option<u8> {
        while self.text.get(self.at)?.is_ascii_whitespace() {
            self.at += 1;
        }
        Some(self.text[self.at])
    }

    fn take(&mut self, byte: u8) -> Option<()> {
        (self.skip()? == byte).then(|| self.at += 1)
    }

    fn text(&mut self) -> Option<String> {
        self.take(b'"')?;
        let mut out = Vec::new();
        loop {
            let byte = *self.text.get(self.at)?;
            self.at += 1;
            match byte {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let byte = *self.text.get(self.at)?;
                    self.at += 1;
                    match byte {
                        // No name that matters has one.
                        b'u' => {
                            self.at += 4;
                            out.push(b'?');
                        }
                        b'n' | b't' | b'r' | b'b' | b'f' => out.push(b' '),
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
    }

    fn number(&mut self) -> Option<f64> {
        self.skip()?;
        let rest = &self.text[self.at..];
        let is_part = |b: &u8| b.is_ascii_digit() || b"+-.eE".contains(b);
        let len = rest.iter().position(|b| !is_part(b)).unwrap_or(rest.len());
        self.at += len;
        core::str::from_utf8(&rest[..len]).ok()?.parse().ok()
    }

    /// Each entry of an object, by its name.
    fn object(&mut self, each: &mut dyn FnMut(&mut Self, &str) -> Option<()>) -> Option<()> {
        self.take(b'{')?;
        self.deep += 1;
        if self.deep > 8 {
            return None;
        }
        if self.skip()? == b'}' {
            self.at += 1;
        } else {
            loop {
                let name = self.text()?;
                self.take(b':')?;
                each(self, &name)?;
                match self.skip()? {
                    b',' => self.at += 1,
                    b'}' => {
                        self.at += 1;
                        break;
                    }
                    _ => return None,
                }
            }
        }
        self.deep -= 1;
        Some(())
    }

    fn value(&mut self) -> Option<Is> {
        Some(match self.skip()? {
            b'"' => Is::Text(self.text()?),
            b'{' => {
                self.object(&mut |json, _| json.value().map(|_| ()))?;
                Is::Other
            }
            b'[' => {
                self.at += 1;
                let mut list = Vec::new();
                while self.skip()? != b']' {
                    if let Is::Number(number) = self.value()? {
                        list.push(number);
                    }
                    if self.skip()? == b',' {
                        self.at += 1;
                    }
                }
                self.at += 1;
                Is::List(list)
            }
            b't' | b'f' | b'n' => {
                while self.text.get(self.at).is_some_and(u8::is_ascii_alphabetic) {
                    self.at += 1;
                }
                Is::Other
            }
            _ => Is::Number(self.number()?),
        })
    }
}

/// Reads `queue_step oid=%c interval=%u`.
pub(crate) fn form(text: &str, id: f64) -> Option<(&str, Form)> {
    let mut words = text.split_ascii_whitespace();
    let name = words.next()?;
    let mut form = Form {
        id: id as i32,
        parts: [None; MOST],
    };
    for (i, word) in words.enumerate() {
        let (name, kind) = word.split_once('=')?;
        let part = PARTS.iter().find(|(known, _)| *known == name);
        *form.parts.get_mut(i)? = Some((part.map(|(_, part)| *part), kind.contains('s')));
    }
    Some((name, form))
}

/// Whether a list that says `PA0` and that 16 follow each other has this name, and if so
/// what its number is.
fn numbered(entry: &str, is: &Is, name: &str) -> Option<u32> {
    match is {
        Is::Number(number) => (entry == name).then_some(*number as u32),
        Is::List(list) => {
            let [start, count] = list[..] else {
                return None;
            };
            let split = |text: &str| {
                let root = text.trim_end_matches(|c: char| c.is_ascii_digit()).len();
                (root, text[root..].parse::<u32>().unwrap_or(0))
            };
            let ((root, from), (other, at)) = (split(entry), split(name));
            let same = entry[..root] == name[..other];
            let on = at.checked_sub(from).filter(|on| f64::from(*on) < count)?;
            same.then_some(start as u32 + on)
        }
        _ => None,
    }
}

impl Words {
    /// Reads the list that a board has sent, packed as it was, for a head that is wired like
    /// this. `None` if its Klipper does not understand what is needed, or it has not got one
    /// of the pins.
    pub fn read(packed: &[u8], config: &HeadConfig) -> Option<Self> {
        let text = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, 256 << 10);
        Self::unpacked(&text.ok()?, config)
    }

    /// Of a board that understands nothing.
    pub(crate) fn none() -> Self {
        Self {
            says: [None; SAY_COUNT],
            hears: [None; HEAR_COUNT],
            pins: [None; HEAD_PINS],
            speed: 0.0,
            analog: 4095,
            window: 64,
            whys: [[None; 4]; 2],
        }
    }

    #[cfg(feature = "bench")]
    pub(crate) fn set(&mut self, name: &str, form: Form) {
        self.speed = 64e6;
        if let Some(i) = SAYS.iter().position(|known| *known == name) {
            self.says[i] = Some(form);
        }
    }

    fn unpacked(text: &[u8], config: &HeadConfig) -> Option<Self> {
        let wanted = config.pins();
        let mut words = Self::none();
        let mut json = Json {
            text,
            at: 0,
            deep: 0,
        };
        json.object(&mut |json, section| match section {
            "commands" | "responses" => json.object(&mut |json, text| {
                let Is::Number(id) = json.value()? else {
                    return Some(());
                };
                let Some((name, form)) = form(text, id) else {
                    return Some(());
                };
                let (names, to) = match section {
                    "commands" => (SAYS, &mut words.says[..]),
                    _ => (HEARS, &mut words.hears[..]),
                };
                if let Some(i) = names.iter().position(|known| *known == name) {
                    to[i] = Some(form);
                }
                Some(())
            }),
            "enumerations" => json.object(&mut |json, of| match of {
                "pin" => json.object(&mut |json, entry| {
                    let is = json.value()?;
                    for (pin, to) in wanted.iter().zip(&mut words.pins) {
                        if let Some(pin) = pin {
                            *to = to.or(numbered(entry, &is, pin.name()));
                        }
                    }
                    Some(())
                }),
                "static_string_id" => json.object(&mut |json, entry| {
                    let is = json.value()?;
                    for (whys, to) in WHYS.iter().zip(&mut words.whys) {
                        for (why, to) in whys.iter().zip(to) {
                            *to = to.or(numbered(entry, &is, why));
                        }
                    }
                    Some(())
                }),
                _ => json.value().map(|_| ()),
            }),
            "config" => json.object(&mut |json, name| {
                if let Is::Number(number) = json.value()? {
                    match name {
                        "CLOCK_FREQ" => words.speed = number as f32,
                        "ADC_MAX" => words.analog = number as u32,
                        "RECEIVE_WINDOW" => words.window = number as u32,
                        _ => {}
                    }
                }
                Some(())
            }),
            _ => json.value().map(|_| ()),
        })?;
        let missing = |i: usize| match i {
            // Only for those who have one.
            _ if i == Say::ConfigUart as usize || i == Say::Uart as usize => {
                config.driver.is_some()
            }
            _ => true,
        };
        let says = |(i, form): (usize, &Option<Form>)| match form {
            None => !missing(i),
            // A part that nobody here knows cannot be left out.
            Some(form) => form.parts.iter().flatten().all(|(part, _)| part.is_some()),
        };
        let pins = wanted.iter().zip(&words.pins);
        let fits = words.says.iter().enumerate().all(says)
            && words.hears[..Hear::Uart as usize]
                .iter()
                .all(Option::is_some)
            && (config.driver.is_none() || words.hears[Hear::Uart as usize].is_some())
            && pins
                .clone()
                .all(|(wanted, is)| wanted.is_none() || is.is_some())
            && (1e6..=1e9).contains(&words.speed);
        fits.then_some(words)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_counted_on() {
        let list = Is::List([16.0, 8.0].to_vec());
        assert_eq!(numbered("PC0", &list, "PC7"), Some(23));
        assert_eq!(numbered("PC0", &list, "PC8"), None);
        assert_eq!(numbered("PC0", &list, "PB1"), None);
        assert_eq!(numbered("gpio4", &list, "gpio11"), Some(23));
        assert_eq!(numbered("ADC", &Is::Number(254.0), "ADC"), Some(254));
    }

    #[test]
    fn what_makes_no_sense_is_no_list() {
        let pin = hs_cnc::HeadPin::new("PA0", 0, false).unwrap();
        let config = HeadConfig {
            uuid: [0; 6],
            step: pin,
            dir: pin,
            enable: None,
            driver: None,
            heater: None,
            fan: [None; 2],
            nozzle_fan: [None; 2],
            switches: [None; 5],
        };
        for text in [
            "",
            "{",
            "{}",
            "[]",
            "{\"commands\":{\"a\":",
            "{\"config\":{\"b\":\"\\",
        ] {
            assert_eq!(Words::unpacked(text.as_bytes(), &config), None);
        }
        assert_eq!(Words::read(b"nothing", &config), None);
    }
}
