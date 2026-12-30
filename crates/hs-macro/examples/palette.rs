// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a Palette 2 is told, for `tools/klipper/palettes.py`: it reads a `printer.cfg` with `|` between its lines, and then
//! what happens when, in milliseconds: `G` a line of G-code, `P` a line from the Palette, `H` how warm the nozzle is.
//! It writes what goes to the Palette, and what the printer is to do.

use hs_cnc::Stands;
use hs_macro::{Macros, PaletteWants};
use std::io::{BufRead, stdin};

struct Both {
    macros: Macros,
    all: Vec<(u32, String, String)>,
    now: u32,
    nozzle: f32,
    /// Until when it moves.
    moves: u32,
}

impl Both {
    /// Goes on until then.
    fn run(&mut self, until: u32) {
        while self.now < until {
            self.now += 10;
            self.macros.tick(self.now);
            while let Some(at) = self
                .all
                .iter()
                .position(|one| one.0 <= self.now && one.1 != "G")
            {
                let (_, kind, what) = self.all.remove(at);
                match &*kind {
                    "P" => self.macros.palette_hears(format!("{what}\n").as_bytes()),
                    _ => self.nozzle = what.parse().unwrap(),
                }
            }
            while let Some(wants) = self.macros.palette_wants() {
                match wants {
                    PaletteWants::Print(name) => println!("does print {name}"),
                    wants => println!("does {wants:?}"),
                }
            }
            if let Some(line) = self.macros.palette_says(self.now > self.moves, self.nozzle) {
                println!("says {}", line.trim());
            }
            if self.macros.wants() {
                self.does("");
            }
        }
    }

    /// A line of G-code, or what waits.
    fn does(&mut self, line: &str) {
        let mut call = Some(line.as_bytes().to_vec());
        loop {
            let mut out = Vec::new();
            let is_over =
                match self
                    .macros
                    .go_on(call.take().as_deref(), &Stands::at_first(), &mut out)
                {
                    Ok(is_over) => is_over,
                    Err(why) => {
                        println!("fails {}", why.0);
                        return;
                    }
                };
            for line in String::from_utf8(out).unwrap().lines() {
                match line.strip_prefix("G4 P") {
                    Some(ms) => self.run(self.now + ms.parse::<u32>().unwrap()),
                    None => {
                        if let Some((piece, speed)) =
                            line.strip_prefix("G1 E").and_then(|is| is.split_once(" F"))
                        {
                            let [piece, speed] =
                                [piece, speed].map(|is| is.parse::<f32>().unwrap());
                            self.moves = self.now + (piece / speed * 60_000.0) as u32;
                        }
                        println!("does {line}");
                    }
                }
            }
            if is_over {
                return;
            }
        }
    }
}

fn main() {
    let mut lines = stdin().lock().lines().map(|line| line.expect("text"));
    let config = lines.next().expect("the settings").replace('|', "\n");
    let mut both = Both {
        macros: Macros::read(&config).unwrap_or_else(|why| panic!("{}", why.0)),
        all: Vec::new(),
        now: 0,
        nozzle: 20.0,
        moves: 0,
    };
    both.macros.palette_files(
        ["one.mcf.gcode", "two.gcode", "three.mcf.gcode"]
            .map(String::from)
            .into_iter(),
    );
    let mut job = Vec::new();
    for line in lines {
        let mut parts = line.splitn(3, ' ');
        let mut next = || parts.next().unwrap_or("").to_string();
        let (at, kind, what) = (next().parse::<u32>().unwrap(), next(), next());
        match &*kind {
            "G" => job.push((at, what)),
            _ => both.all.push((at, kind, what)),
        }
    }
    for (at, line) in job {
        both.run(at);
        both.does(&line);
    }
    let end = both.all.iter().map(|one| one.0).max().unwrap_or(0);
    both.run(end.max(both.now) + 30_000);
}
