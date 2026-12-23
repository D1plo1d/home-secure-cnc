// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a real machine adds: ringing belts and squashed filament.

/// Samples a second in a path.
const HZ: f64 = 10_000.0;

/// Where a head on springy belts goes when its motors go along `path` (one
/// axis, every 100 µs): it rings at `hertz`, dying down with `damping`.
pub fn springy(path: &[f64], hertz: f64, damping: f64) -> Vec<f64> {
    const PARTS: usize = 10;
    let omega = 2.0 * std::f64::consts::PI * hertz;
    let dt = 1.0 / HZ / PARTS as f64;
    let (mut at, mut speed) = (path[0], 0.0);
    let mut before = path[0];
    path.iter()
        .map(|&motor| {
            for part in 0..PARTS {
                let motor = before + (motor - before) * (part as f64 + 0.5) / PARTS as f64;
                speed += (omega * omega * (motor - at) - 2.0 * damping * omega * speed) * dt;
                at += speed * dt;
            }
            before = motor;
            at
        })
        .collect()
}

/// How much plastic has come out of a nozzle, when filament has been pushed in
/// along `filament` (mm, every 100 µs). It takes `softness` millimetres of
/// extra filament, squashed, to press out one mm/s.
pub fn ooze(filament: &[f64], softness: f64) -> Vec<f64> {
    const PARTS: usize = 10;
    let dt = 1.0 / HZ / PARTS as f64;
    let mut out = filament[0];
    let mut before = filament[0];
    filament
        .iter()
        .map(|&pushed| {
            for part in 0..PARTS {
                let pushed = before + (pushed - before) * (part as f64 + 0.5) / PARTS as f64;
                out += (pushed - out) / softness * dt;
            }
            before = pushed;
            out
        })
        .collect()
}
