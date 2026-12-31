// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a board understands. Each says so itself: Klipper gives every one a list of what can be
//! said to it and what it says, and the numbers for those, which differ from one to the next.
//!
//! The list takes memory to unpack, so this is for the core with the network.

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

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
    Offset "offset", Data "data", Position "pos", CsHigh "cs_active_high", Miso "miso_pin",
    Mosi "mosi_pin", Sclk "sclk_pin", Mode "mode", Rate "rate", PulseTicks "pulse_ticks",
    Bus "spi_bus", Size "data_size", BitMost "bit_max_ticks", ResetLeast "reset_min_ticks",
    Gain "gain_channel", Enable "enable", HeadOid "head_oid", FirstGain "chA_gc", SecondGain "chB_gc", Duty "duty", Dout "dout_pin", Trigger "trigger_analog_oid", Filter "sos_filter_oid",
    Sections "max_sections", Scale "scale", ScaleBits "scale_frac_bits", Auto "auto_offset",
    Uses "n_sections", UsesBits "coeff_frac_bits", RawLeast "raw_min", RawMost "raw_max",
    Rule "trigger_analog_type", Force "trigger_value", Wrong "error_reason",
    Monitor "monitor_ticks", Misses "monitor_max", When "homing_clock",
    NextSequence "next_sequence", Buffered "buffered", Takes "query_ticks",
    Overflows "possible_overflows",
    Scl "scl_pin", Sda "sda_pin", Bus2 "i2c_bus", Address2 "address", ReadLen "read_len", Len "len",
    Response "response", Kind "thermocouple_type", Fault "fault", Invalid "max_invalid_count", Wires "spi_oid", Wires2 "i2c_oid", Wires3 "bus_oid", WiresAre "bus_oid_type",
    Poll "poll_ticks", CountClock "count_clock", SpeaksOn "de_pin", Baud "baud", SpeaksAt "de_tx_level", Patient "read_timeout", Gap "gap",
    ChipIs "lis_chip_type", Reads "reg", WiresSay "i2c_bus_status", Sequence "sequence", Success "success", Order "order", Address "addr", Is "val",
    Ready "intb_pin", New "data_ready_pin", How "config", Channel "channel", Channels "num_channels", SectionAt "section_idx", Sos0 "sos0", Sos1 "sos1", Sos2 "sos2", Sos3 "sos3",
    Bus3 "bus", PinIs "sercom_pin_type",
    Tick "tick_ticks", Status "status_ticks", Within "response_ticks", Errors "max_errors", Id "id", Until "timeout_ticks",
    Result "result", Refresh "refresh", Seq "seq", Asserted "asserted",
    Flags "flags", CsPin "cs_pin", DcPin "dc_pin", X "x", Y "y", Wide "w", High "h", Ink "fg", Ground "bg", Colour "color",
    Buttons "button_count", Known "ack_count", Again "retransmit_count", Inverts "invert",
    AngleIs "spi_angle_type", Shift "time_shift",
    Sos4 "sos4", State0 "state0", State1 "state1",
    Exec "exec_oid", Stepper "stepper_oid", PhaseIndex "phase_index", PhaseAdvance "phase_advance", Amp "amp", Swap "swap",
    StartClock "start_clock", RunsTimer "run_timer", MsCnt "mscnt", NextOid "next_oid", Harm "harm", Mag "mag", Pha "pha",
    Band "vband", Active "active", Dur "dur", PhaStart "pha_start", PhaDiff "pha_diff", MagStart "mag_start",
    MagDiff "mag_diff", Duration "duration", Speed "v", HalfAccel "ha", Anew "reanchor", Overflow "overflow",
    Snap "snapmax", Jump "jumpmax",
}

/// How many parts something has at most.
const MOST: usize = 14;

/// What can be said, and heard.
macro_rules! lists {
    ($(#[$doc:meta])* $list:ident $all:ident $count:ident: $($word:ident $name:literal,)*) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $list { $($word,)* }
        const $all: &[&str] = &[$($name,)*];
        const $count: usize = $all.len();
        impl $list {
            #[allow(dead_code)]
            pub(crate) const ALL: [Self; $count] = [$(Self::$word,)*];
        }
    };
}

lists! {
    /// What is said to a board.
    Say SAYS SAY_COUNT:
    Oids "allocate_oids", GetConfig "get_config", Finalize "finalize_config",
    GetClock "get_clock", Reset "reset", ConfigStepper "config_stepper", Steps "queue_step",
    Dir "set_next_step_dir", From "reset_step_clock", ConfigOut "config_digital_out",
    Cycle "set_digital_out_pwm_cycle", Power "queue_digital_out",
    ConfigPwm "config_pwm_out", Pwm "queue_pwm_out", Set "update_digital_out",
    ConfigAnalog "config_analog_in", Analog "query_analog_in", ConfigSwitch "config_endstop",
    Watch "endstop_home", AskSwitch "endstop_query_state", ConfigSync "config_trsync",
    Sync "trsync_start", StopOn "stepper_stop_on_trigger",
    ConfigUart "config_tmcuart", Uart "tmcuart_send",
    ConfigSpi "config_spi", ConfigSpiAlone "config_spi_without_cs", SoftSpi "spi_set_sw_bus", OldSoftSpi "spi_set_software_bus",
    HardSpi "spi_set_bus", SpiSend "spi_send", Spi "spi_transfer",
    ConfigLights "config_neopixel", Lights "neopixel_update", ShowLights "neopixel_send",
    Look "debug_read", ConfigShakes "config_adxl345", Shakes "query_adxl345",
    ConfigLis "config_lis2dw", Lis "query_lis2dw", ConfigBmi "config_bmi160", Bmi "query_bmi160",
    ConfigMpu "config_mpu9250", Mpu "query_mpu9250",
    ConfigIcm "config_icm20948", Icm "query_icm20948",
    ConfigAngle "config_spi_angle", Angle "query_spi_angle",
    ConfigCell "config_hx71x", JoinCell "hx71x_attach_trigger_analog", Weigh "query_hx71x",
    AskCell "query_hx71x_status", Both "hx71x_interleave",
    ConfigCell1 "config_cs1237", JoinCell1 "cs1237_attach_trigger_analog", Weigh1 "query_cs1237",
    AskCell1 "query_cs1237_status",
    ConfigCell2 "config_ads1220", JoinCell2 "ads1220_attach_trigger_analog",
    Weigh2 "query_ads1220", AskCell2 "query_ads1220_status",
    ConfigCell3 "config_ads131m0x", JoinCell3 "ads131m0x_attach_trigger_analog",
    Weigh3 "query_ads131m0x", AskCell3 "query_ads131m0x_status",
    ConfigFilter "config_sos_filter",
    Scale "sos_filter_set_offset_scale", Filter "sos_filter_set_active",
    ConfigTrigger "config_trigger_analog", Range "trigger_analog_set_raw_range",
    Trigger "trigger_analog_set_trigger", WatchCell "trigger_analog_home",
    AskTrigger "trigger_analog_query_state",
    ConfigCoil "config_ldc1612", ConfigCoilPin "config_ldc1612_with_intb",
    JoinCoil "ldc1612_attach_trigger_analog", Coil "query_ldc1612", AskCoil "query_status_ldc1612",
    Section "sos_filter_set_section", State "sos_filter_set_state",
    ConfigHeat "config_thermocouple", AskHeat "query_thermocouple",
    ConfigPair "config_i2c", SoftPair "i2c_set_sw_bus", OldSoftPair "i2c_set_software_bus",
    HardPair "i2c_set_bus", PairSend "i2c_transfer", OldPairSend "i2c_write",
    OldPairRead "i2c_read", Sercom "set_sercom_pin",
    ConfigCounter "config_counter", Counts "query_counter",
    ConfigBehind "config_puppybus_bus", Behind "puppybus_txrx",
    PartBehind "puppybus_part", LongBehind "puppybus_long",
    ConfigHead "config_indx_head", HeadReset "config_indx_head_reset", ResetHead "indx_head_set_reset",
    PollHead "query_indx_head", TellHead "indx_head_set_config", HearHead "indx_head_keepalive",
    AskBeside "indx_head_aux_request", GuardBeside "indx_head_aux_final", JoinHead "indx_head_attach_trigger_analog",
    WeighHead "query_indx_head_loadcell",
    ConfigDisplay "config_display_dma", Display "display_dma_seg", Fill "display_dma_fill",
    Letters "display_dma_aa", MoreLetters "display_dma_aa_data",
    ConfigKnob "config_buttons", KnobPin "buttons_add", Knob "buttons_query", KnobHeard "buttons_ack",
    ConfigHeadShakes "config_indx_head_accel", HeadShakes "query_indx_head_accel",
    ConfigPhase "config_phase_exec", ConfigPhaseDma "config_phase_dma", PhaseStart "phase_exec_start",
    PhaseStop "phase_exec_stop", PhaseGoesBy "phase_exec_analytic", PhaseChain "phase_exec_chain",
    PhaseEven "phase_exec_set_corr", PhaseBand "phase_exec_blend", PhaseSweep "phase_exec_sweep",
    PhaseSlack "phase_exec_cs_slack", PhaseGo "phase_exec_seg", PhaseAsk "phase_exec_seg_query",
}

lists! {
    /// What a board says.
    Hear HEARS HEAR_COUNT:
    Config "config", Clock "clock", Shutdown "shutdown", IsShutdown "is_shutdown",
    Analog "analog_in_state", Switch "endstop_state", Synced "trsync_state",
    Uart "tmcuart_response", Spi "spi_transfer_response", Shown "neopixel_result",
    Looked "debug_result", Shakes "sensor_bulk_data", OldShakes "adxl345_data",
    OldTurns "spi_angle_data",
    Heat "thermocouple_result", Pair "i2c_response", OldPair "i2c_read_response",
    Behind "puppybus_response", LongBehind "puppybus_long_response", Counter "counter_state",
    HeadIs "indx_head_status", HeadTold "indx_head_config_ack", Beside "indx_head_aux_response",
    BesideMore "indx_head_aux_data",
    Knob "buttons_state",
    Counted "sensor_bulk_status", Pushed "trigger_analog_state",
    PhaseIs "phase_exec_seg_state",
}

/// How one of them is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Form {
    pub id: i32,
    /// Its parts, in order, and whether each is bytes. `None` for one that is not known.
    pub parts: [Option<(Option<Part>, bool)>; MOST],
}

/// Why a board has stopped by itself, as far as anybody wants to know.
const WHYS: [&[&str]; 3] = [
    &["ADC out of range", "Thermocouple reader fault"],
    &[
        "Timer too close",
        "Rescheduled timer in the past",
        "Missed scheduling of next digital out event",
        "Stepper too far in past",
    ],
    &["INDX head communication lost"],
];

/// What one board understands, and what it calls everything on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub(crate) says: [Option<Form>; SAY_COUNT],
    pub(crate) hears: [Option<Form>; HEAR_COUNT],
    /// What it calls its pins, the number of the first of so many that follow each other.
    pins: Vec<(String, u32, u32)>,
    /// The same of what it has to speak by four wires.
    buses: Vec<(String, u32, u32)>,
    /// Of what it has to speak by two.
    pairs: Vec<(String, u32, u32)>,
    /// And of chips that read a sensor.
    chips: Vec<(String, u32, u32)>,
    /// Which chip it is.
    pub(crate) chip: String,
    /// Ticks a second.
    pub(crate) speed: f32,
    /// What its converter reads at most.
    pub(crate) analog: u32,
    /// What stands for all of the time if its chip shares a pin out by itself.
    pub(crate) pwm: u32,
    /// Bytes that it has room for.
    pub(crate) window: u32,
    /// The sensor read what it never should; something came too late.
    pub(crate) whys: [[Option<u32>; 4]; 3],
    /// What it was asked for last that it has not got.
    lacks: RefCell<String>,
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
fn form(text: &str, id: f64) -> Option<(&str, Form)> {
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

/// An entry that says `PA0`, the number of that, and that 16 follow each other; or only one.
fn entry(name: &str, is: &Is) -> Option<(String, u32, u32)> {
    match is {
        Is::Number(number) => Some((name.into(), *number as u32, 1)),
        Is::List(list) => match list[..] {
            [start, count] => Some((name.into(), start as u32, count as u32)),
            _ => None,
        },
        _ => None,
    }
}

/// The number of what has this name.
fn numbered(all: &[(String, u32, u32)], name: &str) -> Option<u32> {
    let split = |text: &str| {
        let root = text.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        (root, text[root..].parse::<u32>().unwrap_or(0))
    };
    all.iter().find_map(|(first, start, count)| {
        if first == name {
            return Some(*start);
        }
        let ((root, from), (other, at)) = (split(first), split(name));
        let on = at.checked_sub(from).filter(|on| on < count)?;
        (first[..root] == name[..other]).then_some(start + on)
    })
}

impl Words {
    /// Reads the list that a board has sent, packed as it was. `None` if that makes no sense.
    pub fn read(packed: &[u8]) -> Option<Self> {
        let text = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, 256 << 10);
        Self::unpacked(&text.ok()?)
    }

    pub(crate) fn unpacked(text: &[u8]) -> Option<Self> {
        let mut words = Self {
            says: [None; SAY_COUNT],
            hears: [None; HEAR_COUNT],
            pins: Vec::new(),
            buses: Vec::new(),
            pairs: Vec::new(),
            chips: Vec::new(),
            chip: String::new(),
            speed: 0.0,
            analog: 4095,
            pwm: 255,
            window: 64,
            whys: [[None; 4]; 3],
            lacks: RefCell::default(),
        };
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
                "pin" | "spi_bus" | "bus" | "i2c_bus" | "thermocouple_type" | "spi_angle_type" => {
                    json.object(&mut |json, name| {
                        let is = json.value()?;
                        let to = match of {
                            "pin" => &mut words.pins,
                            "thermocouple_type" | "spi_angle_type" => &mut words.chips,
                            "i2c_bus" => &mut words.pairs,
                            _ => &mut words.buses,
                        };
                        to.extend(entry(name, &is));
                        Some(())
                    })
                }
                "static_string_id" => json.object(&mut |json, name| {
                    let Some(one) = entry(name, &json.value()?) else {
                        return Some(());
                    };
                    for (whys, to) in WHYS.iter().zip(&mut words.whys) {
                        for (why, to) in whys.iter().zip(to) {
                            *to = to.or(numbered(core::slice::from_ref(&one), why));
                        }
                    }
                    Some(())
                }),
                _ => json.value().map(|_| ()),
            }),
            "config" => json.object(&mut |json, name| {
                match json.value()? {
                    Is::Number(number) => match name {
                        "CLOCK_FREQ" => words.speed = number as f32,
                        "ADC_MAX" => words.analog = number as u32,
                        "PWM_MAX" => words.pwm = number as u32,
                        "RECEIVE_WINDOW" => words.window = number as u32,
                        _ => {}
                    },
                    Is::Text(text) if name == "MCU" => words.chip = text,
                    _ => {}
                }
                Some(())
            }),
            _ => json.value().map(|_| ()),
        })?;
        (1e6..=1e9).contains(&words.speed).then_some(words)
    }

    /// The number of a pin.
    pub(crate) fn pin(&self, name: &str) -> Option<u32> {
        numbered(&self.pins, name).or_else(|| self.lacks(name))
    }

    /// The same of what speaks by two wires.
    pub(crate) fn pair(&self, name: Option<&str>) -> Option<u32> {
        match name {
            Some(name) if self.pairs.is_empty() => name.parse().ok(),
            Some(name) => numbered(&self.pairs, name),
            None => Some(0),
        }
        .or_else(|| self.lacks(name.unwrap_or("i2c")))
    }

    /// The number of a chip that reads a sensor.
    pub(crate) fn sensor(&self, name: &str) -> Option<u32> {
        numbered(&self.chips, name).or_else(|| self.lacks(name))
    }

    /// The number of what says how far a motor has turned, of those that it can ask by itself.
    pub(crate) fn angle(&self, name: &str) -> Option<u32> {
        numbered(&self.chips, name)
    }

    /// Writes down that it has not got this.
    pub(crate) fn lacks<T>(&self, name: &str) -> Option<T> {
        *self.lacks.borrow_mut() = name.into();
        None
    }

    /// What it was asked for last that it has not got.
    pub(crate) fn lacked(&self) -> String {
        self.lacks.take()
    }

    /// The number of what speaks by four wires, or of the first if it has no name. A board that
    /// has no list of them has a number for a name.
    pub(crate) fn bus(&self, name: Option<&str>) -> Option<u32> {
        match name {
            Some(name) if self.buses.is_empty() => name.parse().ok(),
            Some(name) => numbered(&self.buses, name),
            None => Some(0),
        }
        .or_else(|| self.lacks(name.unwrap_or("spi")))
    }

    /// Whether it knows how to do this. One that wants to know something that nobody here knows
    /// does not count.
    pub(crate) fn can(&self, say: Say) -> bool {
        let knows = |form: &Form| form.parts.iter().flatten().all(|(part, _)| part.is_some());
        let can = self.says[say as usize].as_ref().is_some_and(knows);
        can || self.lacks::<()>(SAYS[say as usize]).is_some()
    }

    /// Whether this is among what it wants to know for that.
    pub(crate) fn asks(&self, say: Say, part: Part) -> bool {
        let form = self.says[say as usize].as_ref();
        form.is_some_and(|form| form.parts.contains(&Some((Some(part), false))))
    }

    /// Whether it says such things.
    pub(crate) fn tells(&self, hear: Hear) -> bool {
        self.hears[hear as usize].is_some() || self.lacks::<()>(HEARS[hear as usize]).is_some()
    }

    /// Whether it knows something that nothing else depends on.
    pub(crate) fn knows(&self, say: Say) -> bool {
        self.says[say as usize].is_some()
    }

    /// Of a board that understands only this, and calls its pins `P0` and so on.
    #[cfg(feature = "bench")]
    pub(crate) fn only(says: &[&str]) -> Self {
        let mut out = Self {
            says: [None; SAY_COUNT],
            hears: [None; HEAR_COUNT],
            pins: [("P0".into(), 0, 64)].to_vec(),
            buses: Vec::new(),
            pairs: Vec::new(),
            chips: Vec::new(),
            chip: String::new(),
            speed: 64e6,
            analog: 4095,
            pwm: 255,
            window: 192,
            whys: [[None; 4]; 3],
            lacks: RefCell::default(),
        };
        for (id, text) in says.iter().enumerate() {
            if let Some((name, form)) = form(text, id as f64)
                && let Some(i) = SAYS.iter().position(|known| *known == name)
            {
                out.says[i] = Some(form);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_counted_on() {
        let all = [("PC0", 16, 8), ("gpio4", 16, 8), ("ADC", 254, 1)];
        let all = all.map(|(name, from, count)| (String::from(name), from, count));
        assert_eq!(numbered(&all, "PC7"), Some(23));
        assert_eq!(numbered(&all, "PC8"), None);
        assert_eq!(numbered(&all, "PB1"), None);
        assert_eq!(numbered(&all, "gpio11"), Some(23));
        assert_eq!(numbered(&all, "ADC"), Some(254));
    }

    #[test]
    fn what_makes_no_sense_is_no_list() {
        for text in [
            "",
            "{",
            "{}",
            "[]",
            "{\"commands\":{\"a\":",
            "{\"config\":{\"b\":\"\\",
        ] {
            assert_eq!(Words::unpacked(text.as_bytes()), None);
        }
        assert_eq!(Words::read(b"nothing"), None);
    }
}
