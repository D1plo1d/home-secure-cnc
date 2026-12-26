// SPDX-License-Identifier: AGPL-3.0-or-later

//! Enough G-code to print a sliced file: `G0`, `G1`, `G28`, `G90` to `G92`,
//! `M82` and `M83`. Everything else is passed over.

use hs_motion::{Beam, Move};

/// Reads the moves of a file, for a machine that starts at the origin.
///
/// # Errors
///
/// A line with a word that is not a letter and a number.
pub fn moves(text: &str) -> Result<Vec<Move>, String> {
    let mut moves = Vec::new();
    let mut at = [0.0f64; 4];
    // What `G92` has the program call the place where the machine is.
    let mut offset = [0.0f64; 4];
    let mut speed = 50.0f64;
    let (mut relative, mut relative_e) = (false, false);
    for (number, line) in text.lines().enumerate() {
        let line = line.split(';').next().unwrap_or_default();
        let mut words = line.split_whitespace();
        let Some(command) = words.next() else {
            continue;
        };
        let command = command.to_ascii_uppercase();
        if !matches!(
            command.as_str(),
            "G0" | "G1" | "G28" | "G90" | "G91" | "G92" | "M82" | "M83"
        ) {
            continue;
        }
        let mut given = [None; 4];
        let mut feed = None;
        for word in words {
            let bad = || format!("line {}: cannot read {word:?}", number + 1);
            let letter = word.chars().next().ok_or_else(bad)?;
            let value = &word[letter.len_utf8()..];
            let axis = match letter.to_ascii_uppercase() {
                'X' => 0,
                'Y' => 1,
                'Z' => 2,
                'E' => 3,
                'F' => {
                    feed = Some(value.parse::<f64>().map_err(|_| bad())?);
                    continue;
                }
                _ => continue,
            };
            given[axis] = Some(if command == "G28" {
                0.0
            } else {
                value.parse::<f64>().map_err(|_| bad())?
            });
        }
        match command.as_str() {
            "G90" => (relative, relative_e) = (false, false),
            "G91" => (relative, relative_e) = (true, true),
            "M82" => relative_e = false,
            "M83" => relative_e = true,
            "G92" => {
                for i in 0..4 {
                    if let Some(called) = given[i] {
                        offset[i] = at[i] - called;
                    }
                }
            }
            "G28" => {
                for i in 0..3 {
                    if given[i].is_some() || given == [None; 4] {
                        (at[i], offset[i]) = (0.0, 0.0);
                    }
                }
                moves.push(to(at, 0.0, speed));
            }
            _ => {
                speed = feed.map_or(speed, |feed| feed / 60.0);
                let before = at;
                for i in 0..4 {
                    if let Some(value) = given[i] {
                        let relative = if i == 3 { relative_e } else { relative };
                        at[i] = value + if relative { at[i] } else { offset[i] };
                    }
                }
                if at != before {
                    moves.push(to(at, at[3] - before[3], speed));
                }
            }
        }
    }
    Ok(moves)
}

fn to(at: [f64; 4], extrude: f64, speed: f64) -> Move {
    Move {
        to: [at[0] as f32, at[1] as f32, at[2] as f32],
        extrude: extrude as f32,
        speed: speed as f32,
        beam: Beam::Off,
        mark: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_slicers_write() {
        let text = "; a comment\nG28\nM82\nG92 E0\nG1 X10 Y5 E1.5 F1800 ; line\n\
                    M104 S200\ng1 x20 e2\nG92 E0\nG1 E-0.8 F2400\nG91\nG0 Z0.2\n";
        let moves = moves(text).unwrap();
        assert_eq!(moves.len(), 5);
        assert_eq!(moves[1], to([10.0, 5.0, 0.0, 0.0], 1.5, 30.0));
        assert_eq!(moves[2], to([20.0, 5.0, 0.0, 0.0], 0.5, 30.0));
        assert_eq!(moves[3].extrude, -0.8);
        assert_eq!(moves[4], to([20.0, 5.0, 0.2, 0.0], 0.0, 40.0));
    }

    #[test]
    fn says_where_it_cannot_read() {
        assert_eq!(
            moves("G28\nG1 Xten").unwrap_err(),
            "line 2: cannot read \"Xten\""
        );
    }
}
