// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bambu Lab's printers print a `.gcode.3mf`: a zip with the G-code in it, and a little about
//! it. This makes one around G-code while that goes through, so that nobody has to keep it.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use md5::{Digest, Md5};

const TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/><Default Extension="gcode" ContentType="text/x.gcode"/></Types>
"#;
const RELATIONS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>
"#;
const MODEL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2013/12"><resources/><build/></model>
"#;
const SETTINGS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<config><plate><metadata key="plater_id" value="1"/><metadata key="plater_name" value=""/><metadata key="locked" value="false"/><metadata key="gcode_file" value="Metadata/plate_1.gcode"/></plate></config>
"#;
/// Where the G-code is in it.
pub(crate) const PLATE: &str = "Metadata/plate_1.gcode";

/// Flags of an entry whose length and sum come after it.
const AFTER: u16 = 1 << 3;
/// 1 January 1980, which is how a zip says that nobody knows.
const NO_DAY: u16 = 0x21;

struct Entry {
    name: &'static str,
    flags: u16,
    sum: u32,
    len: u32,
    at: u32,
}

/// Looks for which of the filaments in the slicer's list it is that a file prints with. It
/// says so where that is loaded: `T2`, and Bambu Lab's also `M620 S2A`.
#[derive(Default)]
pub(crate) struct Which {
    line: Vec<u8>,
    found: u16,
}

impl Which {
    pub(crate) fn look(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte != b'\n' {
                // As much as it takes.
                if self.line.len() < 16 {
                    self.line.push(byte);
                }
                continue;
            }
            let line = core::str::from_utf8(&self.line).unwrap_or("").trim_end();
            let number = match line.strip_prefix("M620 S") {
                Some(rest) => rest.split_once('A').map(|(number, _)| number),
                None => line.strip_prefix('T'),
            };
            // Higher numbers mean something else.
            let number = number.and_then(|number| number.parse::<u8>().ok());
            if let Some(number) = number.filter(|number| *number < 16) {
                self.found |= 1 << number;
            }
            self.line.clear();
        }
    }

    /// What comes next does not go on where the last ended.
    pub(crate) fn forget(&mut self) {
        self.line.clear();
    }

    /// All of them, from 0, the lowest first. Without a word about it, that is the first.
    pub(crate) fn all(&self) -> impl Iterator<Item = u8> {
        let found = self.found.max(1);
        (0..16).filter(move |no| found & 1 << no != 0)
    }
}

/// One on its way.
pub(crate) struct Pack {
    /// For the printer.
    pub(crate) out: Vec<u8>,
    /// How much of it there has been.
    at: u32,
    entries: Vec<Entry>,
    /// How much G-code is still to come.
    pub(crate) left: u32,
    len: u32,
    crc: crc32fast::Hasher,
    md5: Md5,
    pub(crate) which: Which,
}

impl Pack {
    /// One around so many bytes of G-code.
    pub(crate) fn new(len: u32) -> Self {
        let mut pack = Self {
            out: Vec::new(),
            at: 0,
            entries: Vec::new(),
            left: len,
            len,
            crc: crc32fast::Hasher::new(),
            md5: Md5::new(),
            which: Which::default(),
        };
        pack.add("[Content_Types].xml", TYPES);
        pack.add("_rels/.rels", RELATIONS);
        pack.add("3D/3dmodel.model", MODEL);
        pack.add("Metadata/model_settings.config", SETTINGS);
        pack.begin(PLATE, AFTER, 0, 0);
        pack
    }

    fn put(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
        self.at += bytes.len() as u32;
    }

    fn begin(&mut self, name: &'static str, flags: u16, sum: u32, len: u32) {
        let at = self.at;
        self.put(b"PK\x03\x04");
        self.head(flags, sum, len, name);
        self.put(&[0; 2]);
        self.put(name.as_bytes());
        self.entries.push(Entry {
            name,
            flags,
            sum,
            len,
            at,
        });
    }

    /// What is the same in both of a zip's lists.
    fn head(&mut self, flags: u16, sum: u32, len: u32, name: &str) {
        // Version 2.0, kept as it is, at midnight.
        for word in [20, flags, 0, 0, NO_DAY] {
            self.put(&word.to_le_bytes());
        }
        for word in [sum, len, len] {
            self.put(&word.to_le_bytes());
        }
        self.put(&(name.len() as u16).to_le_bytes());
    }

    fn add(&mut self, name: &'static str, text: &str) {
        let sum = crc32fast::hash(text.as_bytes());
        self.begin(name, 0, sum, text.len() as u32);
        self.put(text.as_bytes());
    }

    /// The next of the G-code. After the last of it the rest follows by itself.
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        self.crc.update(bytes);
        self.md5.update(bytes);
        self.which.look(bytes);
        self.put(bytes);
        self.left -= bytes.len() as u32;
        if self.left == 0 {
            self.finish();
        }
    }

    fn finish(&mut self) {
        let (sum, len) = (self.crc.clone().finalize(), self.len);
        self.put(b"PK\x07\x08");
        for word in [sum, len, len] {
            self.put(&word.to_le_bytes());
        }
        if let Some(plate) = self.entries.last_mut() {
            (plate.sum, plate.len) = (sum, len);
        }
        let mut md5 = String::new();
        for byte in self.md5.finalize_reset() {
            md5.push_str(&format!("{byte:02X}"));
        }
        self.add("Metadata/plate_1.gcode.md5", &md5);
        let filaments = self.which.all();
        let filaments: String = filaments
            .map(|no| format!("<filament id=\"{}\"/>", no + 1))
            .collect();
        let about = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<config><header><header_item key=\"X-BBL-Client-Type\" value=\"slicer\"/></header><plate><metadata key=\"index\" value=\"1\"/>{filaments}</plate></config>\n"
        );
        self.add("Metadata/slice_info.config", &about);
        let start = self.at;
        let entries = core::mem::take(&mut self.entries);
        for entry in &entries {
            self.put(b"PK\x01\x02");
            self.put(&20u16.to_le_bytes());
            self.head(entry.flags, entry.sum, entry.len, entry.name);
            // No more about it, no remark, the first disk, nothing special.
            self.put(&[0; 12]);
            self.put(&entry.at.to_le_bytes());
            self.put(entry.name.as_bytes());
        }
        let len = self.at - start;
        let count = entries.len() as u16;
        self.put(b"PK\x05\x06");
        for word in [0, 0, count, count] {
            self.put(&word.to_le_bytes());
        }
        self.put(&len.to_le_bytes());
        self.put(&start.to_le_bytes());
        self.put(&[0; 2]);
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::vec;

    /// What Python, which has a zip reader of its own, finds in it.
    const LOOK: &str = "
import sys, io, zipfile, hashlib
from xml.dom import minidom
z = zipfile.ZipFile(io.BytesIO(sys.stdin.buffer.read()))
assert z.testzip() is None
g = z.read('Metadata/plate_1.gcode')
assert z.read('Metadata/plate_1.gcode.md5').decode() == hashlib.md5(g).hexdigest().upper()
for name in z.namelist():
    if not name.startswith('Metadata/plate_1'): minidom.parseString(z.read(name))
print(len(g), len(z.namelist()), 'filament id=\"3\"' in z.read('Metadata/slice_info.config').decode())
";

    #[test]
    fn another_zip_reader_finds_everything_in_it() {
        let gcode = "; a file\nG28\nM620 S255\nT1000\nM620 S2A\nT2\nM621 S2A\n".to_string()
            + &"G1 X1 Y2 E0.1\n".repeat(5000);
        let mut pack = Pack::new(gcode.len() as u32);
        for piece in gcode.as_bytes().chunks(777) {
            pack.feed(piece);
        }
        assert_eq!((pack.which.all().collect(), pack.left), (vec![2], 0));
        assert_eq!(pack.at as usize, pack.out.len());
        let mut python = Command::new("python3")
            .args(["-c", LOOK])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        python.stdin.take().unwrap().write_all(&pack.out).unwrap();
        let said = python.wait_with_output().unwrap();
        assert!(said.status.success());
        let said = String::from_utf8(said.stdout).unwrap();
        assert_eq!(said.trim(), format!("{} 7 True", gcode.len()));
    }

    use std::string::ToString;

    #[test]
    fn several_filaments_are_noticed() {
        let mut which = Which::default();
        assert_eq!(which.all().collect::<Vec<_>>(), [0]);
        which.look(b"T1\nG1 X1\n");
        which.look(b"T5 ; the next\nT");
        assert_eq!(which.all().collect::<Vec<_>>(), [1]);
        which.look(b"3\r\n");
        assert_eq!(which.all().collect::<Vec<_>>(), [1, 3]);
    }
}
