// SPDX-License-Identifier: AGPL-3.0-or-later

//! What this printer is: its pins, its motors, its size.
//!
//! **The pins are placeholders.** There is no such board yet. Change them, and
//! everything in [`profile`], to match the machine.

use esp_hal::peripherals::CPU_CTRL;
use hs_cnc::{HeaterConfig, HomeConfig, Kind, Profile, Thermistor, Verify};
use hs_device::Onboarding;
use hs_firmware::{CardHolder, Parts};
use hs_motion::{EngineConfig, Kinematics, Limits, MachineConfig, Shaper, StepperConfig};
use hs_shop::{Can, StationConfig};

use crate::motion::MotionParts;

/// The sensors of the nozzle and the bed: Klipper's `sensor_type`.
pub fn thermistors() -> [Thermistor; 2] {
    [Thermistor::epcos(); 2]
}

/// Cura's name for the printer, for the app to slice with. Its settings come from
/// `HS_PRINTERS` in `.cargo/config.toml`.
const CURA: &str = "creality_ender3";
const _: () = assert!(hs_slicer::knows(CURA));

/// Room for G-code files without an SD card, in bytes. They are in external RAM
/// then, and gone after a restart.
pub const FILE_BYTES: usize = 8 << 20;

/// The ways the printer can be set up. It has no microphone.
pub const ONBOARDING: Onboarding = Onboarding::WIFI.and(Onboarding::BLUETOOTH);

/// Shares the chip out between Home Secure and the motion.
pub fn parts(p: esp_hal::peripherals::Peripherals) -> (Parts, MotionParts, CPU_CTRL<'static>) {
    let home = Parts {
        // A light over the bed, say: what the plain switch of a device drives.
        output: p.GPIO10.into(),
        button: p.GPIO9.into(),
        light: [p.GPIO11.into(), p.GPIO12.into(), p.GPIO13.into()],
        sound: None,
        // Any plain holder for SD cards, at 3.3 V.
        card: Some(CardHolder {
            spi: p.SPI2,
            clock: p.GPIO4.into(),
            to: p.GPIO5.into(),
            from: p.GPIO6.into(),
            select: p.GPIO7.into(),
        }),
        flash: p.FLASH,
        timer: p.TIMG0,
        wifi: p.WIFI,
        bluetooth: p.BT,
        rng: p.RNG,
        adc1: p.ADC1,
        psram: p.PSRAM,
    };
    let motion = MotionParts {
        bus: p.LCD_CAM,
        dma: p.DMA_AXI_CH0,
        // Step and direction of X, Y, Z and the extruder, in the order of the
        // bits in `profile`.
        pulses: [
            p.GPIO14.into(),
            p.GPIO15.into(),
            p.GPIO16.into(),
            p.GPIO17.into(),
            p.GPIO18.into(),
            p.GPIO19.into(),
            p.GPIO20.into(),
            p.GPIO21.into(),
        ],
        // The drivers' enable pin: low for on.
        enable: p.GPIO22.into(),
        // The switches of X, Y and Z, and the filament's: closed to ground.
        switches: [
            p.GPIO36.into(),
            p.GPIO37.into(),
            p.GPIO38.into(),
            p.GPIO39.into(),
        ],
        // The gates of the nozzle's and the bed's heaters, and of the fan. Each
        // needs a resistor to ground, so that it is off while the chip starts
        // or restarts.
        heaters: [p.GPIO40.into(), p.GPIO43.into()],
        fan: p.GPIO42.into(),
        // The nozzle's own fan: Klipper's `[heater_fan]`.
        nozzle_fan: p.GPIO44.into(),
        adc: p.ADC2,
        nozzle_sensor: p.GPIO50,
        bed_sensor: p.GPIO51,
        // What the thermistors are measured against: ground, and the middle of
        // two equal resistors (1 kΩ, 1%) between their supply and ground.
        ground: p.GPIO52,
        half: p.GPIO53,
        watchdog: p.TIMG1,
    };
    (home, motion, p.CPU_CTRL)
}

/// The machine, for the controller.
pub fn profile() -> Profile {
    let motor = |steps_per_mm, axis: u8| StepperConfig {
        steps_per_mm,
        step_bit: 2 * axis,
        dir_bit: 2 * axis + 1,
        reversed: false,
    };
    let home = |fast, slow| HomeConfig {
        at_max: false,
        at: 0.0,
        fast,
        slow,
        back_off: 4.0,
    };
    Profile {
        kind: Kind::Printer,
        engine: EngineConfig {
            machine: MachineConfig {
                kinematics: Kinematics::Cartesian,
                steppers: [
                    motor(80.0, 0),
                    motor(80.0, 1),
                    motor(400.0, 2),
                    motor(415.0, 3),
                ],
                // To be measured on the machine.
                shapers: [Shaper::NONE; 2],
                pressure_advance: 0.0,
                pressure_smooth: 0.04,
            },
            // Gentle, for a machine nobody has tried.
            limits: Limits {
                speed: 150.0,
                accel: 1_500.0,
                axis_speed: [150.0, 150.0, 8.0, 40.0],
                axis_accel: [1_500.0, 1_500.0, 100.0, 1_000.0],
                corner_speed: 5.0,
                cruise_ratio: 0.5,
                extruder_jump: 1.0,
                min: [0.0; 3],
                max: [220.0, 220.0, 220.0],
            },
            start: 0.25,
            patience: 0.1,
        },
        home_order: [0, 1, 2],
        home: [home(40.0, 5.0), home(40.0, 5.0), home(5.0, 1.0)],
        home_z_over: None,
        // As in Klipper's config for the Ender 3 V2. Copy these from the
        // machine's own `printer.cfg`.
        heaters: [
            Some(HeaterConfig {
                min_temp: 0.0,
                max_temp: 250.0,
                max_power: 1.0,
                pid_kp: 21.527,
                pid_ki: 1.063,
                pid_kd: 108.982,
                verify: Verify::NOZZLE,
            }),
            Some(HeaterConfig {
                min_temp: 0.0,
                max_temp: 130.0,
                max_power: 1.0,
                pid_kp: 54.027,
                pid_ki: 0.770,
                pid_kd: 948.182,
                verify: Verify::BED,
            }),
        ],
        coldest: 170.0,
        lift: 10.0,
        retract: 2.0,
        spindle: 0.0,
    }
}

/// The machine, for the queue.
pub fn station() -> StationConfig {
    let limits = profile().engine.limits;
    StationConfig {
        name: "Printer".into(),
        can: Can {
            kind: Kind::Printer,
            // As the slicer calls it, so that files for another are refused.
            model: "Creality Ender-3".into(),
            min: limits.min,
            max: limits.max,
            finest: 100,
            nozzle: 400,
            heat: profile().heaters.map(|h| h.map_or(0.0, |h| h.max_temp)),
            spindle: 0.0,
        },
        cura: CURA.into(),
        way: 100.0,
    }
}
