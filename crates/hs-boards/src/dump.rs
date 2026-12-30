// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2018-2024  Kevin O'Connor <kevin@koconnor.net>
//
// What the registers of what drives a motor hold, as people are to read it, from Klipper's
// klippy/extras/tmc.py and tmc*.py (https://www.klipper3d.org), rewritten in Rust.

//! `DUMP_TMC`: every register that such a chip has, with a name for each of its bits.

use alloc::format;
use alloc::string::{String, ToString};
use hs_cnc::Words;

/// Made by `tools/klipper/drivers.py`: a line with the kind, and then one for each register, with its
/// address, `r` if the chip is asked for it, and its fields. A `-` is behind those that may be
/// negative.
const ALL: &str = include_str!("dump.txt");

/// A register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shows<'a> {
    /// Which kind of chip has it: one of [`KINDS`](crate::KINDS).
    kind: &'a str,
    /// What Klipper calls it.
    pub name: &'a str,
    /// Its address, or which of its answers it is for a TMC2660.
    pub at: u8,
    /// Whether the chip is asked for it. Otherwise it is only known what it was told.
    pub is_asked: bool,
    fields: &'a str,
}

/// All that this kind of chip has, those first that it is asked for, in Klipper's order.
pub fn shows(kind: &str) -> impl Iterator<Item = Shows<'static>> + use<> {
    let mut lines = ALL.lines();
    let kind = lines.find(|line| *line == kind).unwrap_or("");
    let lines = lines.take_while(move |line| !kind.is_empty() && line.contains(' '));
    lines.filter_map(move |line| {
        let mut parts = line.splitn(4, ' ');
        Some(Shows {
            kind,
            name: parts.next()?,
            at: u8::from_str_radix(parts.next()?, 16).ok()?,
            is_asked: parts.next()? == "r",
            fields: parts.next().unwrap_or(""),
        })
    })
}

/// Which register of this kind has a field whose name comes to that, and its bits there:
/// `SET_TMC_FIELD`.
pub(crate) fn field(kind: &str, mark: u64) -> Option<(u8, u32)> {
    let all = shows(kind).filter(|register| !register.name.contains('@'));
    let is = |register: Shows<'static>| {
        let mut fields = register.fields();
        fields.find_map(|(name, mask, _)| {
            (Words::mark(name.as_bytes()) == mark).then_some((register.at, mask))
        })
    };
    all.filter_map(is).last()
}

impl<'a> Shows<'a> {
    /// The name of each field, its bits, and whether it may be negative.
    fn fields(&self) -> impl Iterator<Item = (&'a str, u32, bool)> + use<'a> {
        self.fields.split(' ').filter_map(|field| {
            let (name, mask) = field.split_once(':')?;
            let mask = u32::from_str_radix(mask, 16).ok()?;
            Some(match name.strip_suffix('-') {
                Some(name) => (name, mask, true),
                None => (name, mask, false),
            })
        })
    }

    /// What it holds, as Klipper says it. Of a TMC2208's inputs it is known by what they are which of two
    /// kinds it is.
    pub fn says(&self, value: u32) -> String {
        let is = match self.name.split_once('@') {
            Some(("IOIN", _)) => {
                let of = ["IOIN@TMC222x", "IOIN@TMC220x"][(value >> 8 & 1) as usize];
                shows(self.kind).find(|it| it.name == of)
            }
            _ => None,
        };
        let is = is.unwrap_or(*self);
        let mut out = format!("{:<11} {value:08x}", format!("{}:", is.name));
        for (name, mask, is_signed) in is.fields() {
            let number = (value & mask) >> mask.trailing_zeros();
            let top = mask >> mask.trailing_zeros();
            let number = match is_signed && number > top / 2 {
                true => i64::from(number) - i64::from(top) - 1,
                false => i64::from(number),
            };
            let is = said(self.kind, name, number);
            if !is.is_empty() && is != "0" {
                out += &format!(" {name}={is}");
            }
        }
        out
    }
}

/// What a field says, if that is more than its number.
fn said(kind: &str, name: &str, is: i64) -> String {
    let yes = |what: &str| match is {
        0 => String::new(),
        _ => format!("1({what})"),
    };
    let either = |no: &str, yes: &str| if is == 0 { no } else { yes }.to_string();
    let scaled = |digits: usize, value: f64, unit: &str, behind: usize| {
        format!("0x{is:0digits$x}({value:.behind$}{unit})")
    };
    let number = is as f64;
    match (kind, name) {
        (_, "i_scale_analog") => yes("ExtVREF"),
        (_, "shaft") => yes("Reverse"),
        (_, "reset") => yes("Reset"),
        (_, "drv_err") => yes("ErrorShutdown!"),
        (_, "uv_cp") => yes("Undervoltage!"),
        (_, "version") => format!("{is:#x}"),
        (_, "mres") => format!("{is}({}usteps)", 0x100 >> is),
        (_, "otpw") => yes("OvertempWarning!"),
        (_, "ot") => yes("OvertempError!"),
        (_, "s2ga") => yes("ShortToGND_A!"),
        (_, "s2gb") => yes("ShortToGND_B!"),
        (_, "ola") => yes("OpenLoad_A!"),
        (_, "olb") => yes("OpenLoad_B!"),
        (_, "cs_actual") | ("tmc2660", "se") if is == 0 => "0(Reset?)".into(),
        ("tmc2208" | "tmc2209", "sel_a") => either("0(TMC222x)", "1(TMC220x)"),
        (_, "s2vsa") if kind != "tmc2130" => yes("ShortToSupply_A!"),
        (_, "s2vsb") if kind != "tmc2130" => yes("ShortToSupply_B!"),
        ("tmc2240", "adc_temp" | "overtempprewarning_vth") => {
            scaled(4, (number - 2038.0) / 7.7, "C", 1)
        }
        ("tmc2240", "adc_vsupply" | "overvoltage_vth") => scaled(4, number * 0.009732, "V", 3),
        ("tmc2240", "adc_ain") => scaled(4, number * 0.3052, "mV", 3),
        ("tmc2660", "chm") => either("0(spreadCycle)", "1(constant toff)"),
        ("tmc2660", "vsense") => either("0(305mV)", "1(165mV)"),
        ("tmc2660", "sdoff") => yes("Step/Dir disabled!"),
        ("tmc2660", "diss2g") => yes("Short to GND disabled!"),
        ("tmc5262", "ov") => yes("Overvoltage!"),
        ("tmc5262", "vm_uvlo") => yes("VMUndervoltage!"),
        ("tmc5262", "vccio_uv") => yes("VCCIOUndervoltage!"),
        ("tmc5262", "register_reset") => yes("RegisterReset!"),
        ("tmc5262", "ext_clk") => either("0(Internal16MHz)", "1(ExternalClock)"),
        ("tmc5262", "ext_res_det") => either("0(MissingRREF!)", "1"),
        ("tmc5262", "drv_enn") => either("0(Enabled)", "1(Disabled)"),
        ("tmc5262", "clk_loss") => yes("ClockLoss!"),
        ("tmc5262", "clk_is_stuck") => yes("ClockStuck!"),
        ("tmc5262", "clk_1m0_tmo") => yes("ClockTimeout!"),
        ("tmc5262", "adc_temp" | "overtempprewarning_vth") => {
            scaled(3, 1.042 * number - 264.6, "C", 1)
        }
        ("tmc5262", "adc_vsupply" | "overvoltage_vth") => scaled(3, number * 0.1409, "V", 3),
        ("tmc5262", "angle_meas") => format!("{is}({:.1}deg)", number * 360.0 / 1024.0),
        _ => is.to_string(),
    }
}
