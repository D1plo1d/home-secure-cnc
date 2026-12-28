// SPDX-License-Identifier: AGPL-3.0-or-later

//! What `flash-it.sh` needs on the computer: the slicers and lists that are in this repository,
//! by the names that a printer looks for.
//!
//! ```sh
//! cargo run --release -p hs-cardfill --example files -- stage <file>       # for the flash
//! cargo run --release -p hs-cardfill --example files -- card <directory>   # onto a card in this computer
//! ```

use hs_cardfill::{DIRECTORY, stage};
use hs_shop::{BESIDE, Release};
use std::{env, fs, path::Path, process::ExitCode};

const SIGNATURE: usize = 2420;

fn main() -> ExitCode {
    assert_eq!(DIRECTORY, BESIDE);
    let files: Vec<(&str, &[u8])> = hs_slicer::FILES
        .iter()
        .map(|file| {
            let len = usize::from(u16::from_be_bytes([file[0], file[1]]));
            let release = Release::read(&file[2..2 + len - SIGNATURE]).expect("a release");
            (release.role.file(), *file)
        })
        .collect();
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        ["stage", to] => fs::write(to, stage(&files).expect("room in the flash")),
        ["card", card] => onto(Path::new(card), &files),
        _ => panic!("stage <file> or card <directory>"),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("Could not write to {}: {why}", args[1]);
            ExitCode::FAILURE
        }
    }
}

/// Copies them to a card that this computer has mounted, and reads them back.
fn onto(card: &Path, files: &[(&str, &[u8])]) -> std::io::Result<()> {
    let directory = card.join(DIRECTORY);
    // A card that is not mounted is no reason to make a directory of its name.
    fs::read_dir(card)?;
    fs::create_dir_all(&directory)?;
    for (name, bytes) in files {
        let to = directory.join(name);
        fs::write(&to, bytes)?;
        fs::File::open(&to)?.sync_all()?;
        if fs::read(&to)? != *bytes {
            return Err(std::io::Error::other("it did not keep what was written"));
        }
        println!("  {name}: {} kB", bytes.len().div_ceil(1000));
    }
    Ok(())
}
