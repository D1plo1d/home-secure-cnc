// SPDX-License-Identifier: AGPL-3.0-or-later

//! Makes a slicer into a file that printers take (`docs/slicer.md`):
//!
//! ```sh
//! cargo run --example release -- <role> <interface> <serial> <name> <version> <pack> <to>
//! ```
//!
//! The role is `prints`, `mills`, `reads`, `cuts`, `lists` or `boards`. The interface is the oldest version of it that the slicer can do with, such as `1.0.0`.
//! `HS_RELEASE_SEED` is a file with the 32 bytes that the release key is made from.
//! Without it, it is signed with the development key, which only firmware that was built
//! without a key takes.

use hs_mldsa::SigningKey;
use hs_shop::Role;
use std::{env, fs};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let [role, interface, serial, name, version, pack, to] =
        args.try_into().expect("seven arguments");
    let role = match role.as_str() {
        "prints" => Role::Prints,
        "mills" => Role::Mills,
        "reads" => Role::Reads,
        "cuts" => Role::Cuts,
        "lists" => Role::Lists,
        "boards" => Role::Boards,
        _ => panic!("the role: prints, mills, reads, cuts, lists or boards"),
    };
    let seed: [u8; 32] = match env::var("HS_RELEASE_SEED") {
        Ok(path) => fs::read(path)
            .expect("the seed")
            .try_into()
            .expect("32 bytes"),
        Err(_) => *b"home-safe development not secret",
    };
    let numbers: Vec<u16> = interface
        .split('.')
        .map(|number| number.parse().expect("the interface: numbers"))
        .collect();
    let [major, minor, patch] = numbers[..] else {
        panic!("the interface: three numbers with dots between");
    };
    let pack = fs::read(pack).expect("the pack");
    let release = hs_shop::Release {
        role,
        interface: (major, minor, patch),
        serial: serial.parse().expect("the serial: a number"),
        sha: hs_crypto::kdf::sha256(&[&pack]),
        pack: hs_shop_device::name_of_pack(&pack),
        name,
        version,
    };
    let release = release.to_bytes();
    let signature = SigningKey::from_seed(&seed)
        .0
        .sign(&release, hs_shop_device::SLICER);
    let len = u16::try_from(release.len() + signature.len()).expect("it is short");
    let file = [&len.to_be_bytes()[..], &release, &signature, &pack].concat();
    fs::write(to, file).expect("room");
}
