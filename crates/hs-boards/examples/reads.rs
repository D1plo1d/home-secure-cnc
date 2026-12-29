// SPDX-License-Identifier: AGPL-3.0-or-later

//! Says of each file whether it is a machine's settings, and what is wrong with it if not:
//! `tools/klipper/all.mjs` hands it all that come with Klipper.

fn main() {
    for name in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&name).unwrap();
        let mut out = None;
        match hs_boards::Wiring::read(&text, &mut out) {
            Ok((_, wiring)) => println!("{name}\tok\t{} boards", wiring.boards.len()),
            Err(why) => println!("{name}\t{}\t{} {:?}", why.section, why.key, why.why),
        }
    }
}
