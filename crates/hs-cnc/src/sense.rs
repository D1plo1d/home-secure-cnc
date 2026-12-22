// SPDX-License-Identifier: GPL-3.0-or-later

use libm::logf;

/// A thermistor between the pin and ground, with a resistor to the supply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thermistor {
    /// The resistor to the supply, in ohms.
    pub pull_up: f32,
    /// The thermistor at 25 °C, in ohms.
    pub cold: f32,
    /// Its beta, in kelvin.
    pub beta: f32,
}

impl Thermistor {
    /// The usual one: 100 kΩ, beta 3950, with 4.7 kΩ.
    pub const USUAL: Self = Self {
        pull_up: 4_700.0,
        cold: 100_000.0,
        beta: 3950.0,
    };

    /// The temperature, °C, from the pin's share of the supply voltage, 0 to 1.
    /// `None` if it is unplugged or shorted.
    pub fn read(&self, share: f32) -> Option<f32> {
        // Unplugged, the pin is at the supply; at 0 °C it is at 98.6% of it.
        if !(0.005..=0.993).contains(&share) {
            return None;
        }
        let ohms = self.pull_up * share / (1.0 - share);
        let kelvin = 1.0 / (1.0 / 298.15 + logf(ohms / self.cold) / self.beta);
        Some(kelvin - 273.15)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_usual_thermistor() {
        let share = |ohms: f32| ohms / (ohms + 4_700.0);
        // Worked out from the beta equation, the other way round. A real bead is a
        // few degrees off it when hot.
        for (ohms, wanted) in [
            (336206.0, 0.0),
            (100_000.0, 25.0),
            (6975.0, 100.0),
            (626.0, 210.0),
        ] {
            let read = Thermistor::USUAL.read(share(ohms)).unwrap();
            assert!((read - wanted).abs() < 0.2, "{read}, not {wanted}");
        }
        for broken in [0.0, 0.001, 0.999, 1.0, f32::NAN] {
            assert_eq!(Thermistor::USUAL.read(broken), None);
        }
    }
}
