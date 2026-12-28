// SPDX-License-Identifier: AGPL-3.0-or-later

//! An SD card that is a file on this computer. What is on it is written by what
//! the device has (`hs_shelf::files`), so `card.img` can be looked at as any
//! card's image can.

use hs_device::FileProblem;
use hs_shelf::card::Volume;
use hs_shelf::card::embedded_sdmmc::{Block, BlockCount, BlockDevice, BlockIdx};
use hs_shelf::files::{KEPT, MACHINE};
use hs_shop::{Files, Keeps};
use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread;

/// As large as the smallest card that is usually sold as FAT32. It takes no more
/// of the disk than what is written to it.
const BYTES: u64 = 4 << 30;
/// Where the partition begins, in sectors.
const START: u64 = 2048;

type CardFiles = hs_shelf::files::Files<Image>;
/// The shop's files, and pieces of others' that the device keeps.
type Task = Box<dyn FnOnce(&mut [CardFiles; 2]) + Send>;

/// The card, in a thread of its own: it is made for a device that has but one.
#[derive(Clone)]
pub struct Card {
    tasks: Sender<Task>,
    /// Which of the two.
    place: usize,
    /// Whether it is in the device.
    is_in: Arc<AtomicBool>,
    /// Whether the device has found that it is not.
    lost: Arc<AtomicBool>,
}

impl Card {
    /// The card whose bytes are at `path`: a new one, formatted, if there is
    /// nothing there.
    pub fn open(path: &Path) -> io::Result<Self> {
        if !path.exists() {
            format(path)?;
        }
        Self::with(File::options().read(true).write(true).open(path)?)
    }

    /// A new card that is gone when this program ends.
    pub fn passing() -> io::Result<Self> {
        let path = std::env::temp_dir().join(format!("shop-sim-{}.img", std::process::id()));
        format(&path)?;
        let file = File::options().read(true).write(true).open(&path)?;
        // It is there as long as it is open.
        std::fs::remove_file(&path)?;
        Self::with(file)
    }

    fn with(file: File) -> io::Result<Self> {
        let is_in = Arc::new(AtomicBool::new(true));
        let image = Image {
            file: RefCell::new(file),
            is_in: is_in.clone(),
        };
        let (tasks, todo) = channel::<Task>();
        let (say, hear) = channel();
        thread::spawn(move || {
            // Nobody can take this card to another device, so its key is no
            // secret.
            let secret = |n| hs_crypto::kdf::SymmetricKey::from_bytes([n; 32]);
            let random = |out: &mut [u8]| getrandom::fill(out).expect("OS randomness");
            let files = Volume::open(image).and_then(|v| {
                let own = CardFiles::open(v.clone(), MACHINE, secret(7), random)?;
                Ok([own, CardFiles::open(v, KEPT, secret(8), random)?])
            });
            let mut files = match files {
                Ok(files) => files,
                Err(problem) => {
                    let _ = say.send(Err(problem));
                    return;
                }
            };
            let _ = say.send(Ok(()));
            for task in todo {
                task(&mut files);
            }
        });
        match hear.recv() {
            Ok(Ok(())) => Ok(Self {
                tasks,
                place: 0,
                is_in,
                lost: Arc::default(),
            }),
            Ok(Err(problem)) => Err(io::Error::other(format!("{problem:?}"))),
            Err(_) => Err(io::Error::other("the card's thread is gone")),
        }
    }

    /// Whether it is in the device; the switch that takes it out, or puts it in.
    pub fn slot(&self) -> Arc<AtomicBool> {
        self.is_in.clone()
    }

    /// What the device keeps for others, on the same card.
    pub fn kept(&self) -> Kept {
        Kept(Self {
            place: 1,
            ..self.clone()
        })
    }

    fn ask<R: Send + 'static>(&self, what: impl FnOnce(&mut CardFiles) -> R + Send + 'static) -> R {
        let (say, hear) = channel();
        let (lost, place) = (self.lost.clone(), self.place);
        let task = Box::new(move |files: &mut [CardFiles; 2]| {
            let done = what(&mut files[place]);
            if files[place].is_lost() {
                lost.store(true, Ordering::Relaxed);
            }
            let _ = say.send(done);
        });
        self.tasks.send(task).expect("the card's thread");
        hear.recv().expect("the card's thread")
    }
}

/// See [`Card::kept`].
pub struct Kept(Card);

fn problem(problem: hs_shelf::card::Problem) -> FileProblem {
    match problem {
        hs_shelf::card::Problem::Full => FileProblem::Full,
        _ => FileProblem::Lost,
    }
}

impl hs_device::Files for Kept {
    fn list(&self) -> Vec<(u32, u32)> {
        self.0.ask(|files| files.list().collect())
    }
    fn is_lost(&self) -> bool {
        self.0.lost.load(Ordering::Relaxed)
    }
    fn create(&mut self, id: u32, len: u32) -> Result<bool, FileProblem> {
        self.0
            .ask(move |files| files.create(id, len).map_err(problem))
    }
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> Result<bool, FileProblem> {
        let bytes = bytes.to_vec();
        self.0
            .ask(move |files| files.write(id, at, &bytes).map_err(problem))
    }
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> Result<usize, FileProblem> {
        let len = out.len();
        let read = self.0.ask(move |files| {
            let mut bytes = vec![0; len];
            let count = files.read(id, at, &mut bytes).map_err(problem)?;
            bytes.truncate(count);
            Ok(bytes)
        })?;
        out[..read.len()].copy_from_slice(&read);
        Ok(read.len())
    }
    fn remove(&mut self, id: u32) -> Result<(), FileProblem> {
        self.0.ask(move |files| files.remove(id).map_err(problem))
    }
}

impl Files for Card {
    fn create(&mut self, id: u32, len: u32) -> bool {
        self.ask(move |files| files.create(id, len) == Ok(true))
    }
    fn write(&mut self, id: u32, at: u32, bytes: &[u8]) -> bool {
        let bytes = bytes.to_vec();
        self.ask(move |files| files.write(id, at, &bytes) == Ok(true))
    }
    fn read(&mut self, id: u32, at: u32, out: &mut [u8]) -> usize {
        let mut bytes = vec![0; out.len()];
        let bytes = self.ask(move |files| {
            let count = files.read(id, at, &mut bytes).unwrap_or(0);
            bytes.truncate(count);
            bytes
        });
        out[..bytes.len()].copy_from_slice(&bytes);
        bytes.len()
    }
    fn remove(&mut self, id: u32) {
        // If it is gone, `keeps` says so.
        let _ = self.ask(move |files| files.remove(id));
    }
    fn list(&self) -> Vec<(u32, u32)> {
        self.ask(|files| files.list().collect())
    }
    fn save(&mut self, id: u32) -> bool {
        self.ask(move |files| files.save(id) == Ok(true))
    }
    fn cut(&self) -> Vec<(u32, u32)> {
        self.ask(|files| files.cut().collect())
    }
    fn rescue(&mut self, id: u32) -> bool {
        self.ask(move |files| files.rescue(id))
    }
    fn read_beside(&mut self, directory: &str, name: &str, at: u32, out: &mut [u8]) -> usize {
        let (directory, name) = (directory.to_owned(), name.to_owned());
        let mut bytes = vec![0; out.len()];
        let bytes = self.ask(move |files| {
            let count = files.read_beside(&directory, &name, at, &mut bytes);
            bytes.truncate(count.unwrap_or(0));
            bytes
        });
        out[..bytes.len()].copy_from_slice(&bytes);
        bytes.len()
    }
    fn keeps(&self) -> Keeps {
        match self.lost.load(Ordering::Relaxed) {
            false => Keeps::Lasting,
            true => Keeps::Lost,
        }
    }
}

/// The card's sectors.
struct Image {
    file: RefCell<File>,
    is_in: Arc<AtomicBool>,
}

impl Image {
    fn at(&self, sector: BlockIdx) -> io::Result<std::cell::RefMut<'_, File>> {
        if !self.is_in.load(Ordering::Relaxed) {
            return Err(io::Error::other("no card"));
        }
        let mut file = self.file.borrow_mut();
        file.seek(SeekFrom::Start(u64::from(sector.0) * 512))?;
        Ok(file)
    }
}

impl BlockDevice for Image {
    type Error = io::Error;
    fn read(&self, blocks: &mut [Block], start: BlockIdx) -> io::Result<()> {
        let mut file = self.at(start)?;
        blocks
            .iter_mut()
            .try_for_each(|block| file.read_exact(&mut block.contents))
    }
    fn write(&self, blocks: &[Block], start: BlockIdx) -> io::Result<()> {
        let mut file = self.at(start)?;
        blocks
            .iter()
            .try_for_each(|block| file.write_all(&block.contents))
    }
    fn num_blocks(&self) -> io::Result<BlockCount> {
        Ok(BlockCount((BYTES / 512) as u32))
    }
}

/// The partition, for the one who formats it.
struct Partition(File);

impl Read for Partition {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.0.read(out)
    }
}
impl Write for Partition {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
impl Seek for Partition {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let start = START * 512;
        let to = match to {
            SeekFrom::Start(at) => SeekFrom::Start(at + start),
            to => to,
        };
        self.0.seek(to).map(|at| at.saturating_sub(start))
    }
}

/// Makes a card as they are sold: one FAT32 partition.
fn format(path: &Path) -> io::Result<()> {
    let unfinished = path.with_extension("new");
    let mut file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&unfinished)?;
    file.set_len(BYTES)?;
    let sectors = (BYTES / 512 - START) as u32;
    let mut first = [0; 512];
    let entry = &mut first[446..462];
    entry[4] = 0x0c;
    entry[8..12].copy_from_slice(&(START as u32).to_le_bytes());
    entry[12..].copy_from_slice(&sectors.to_le_bytes());
    first[510..].copy_from_slice(&[0x55, 0xaa]);
    file.write_all(&first)?;
    let options = fatfs::FormatVolumeOptions::new()
        .fat_type(fatfs::FatType::Fat32)
        .total_sectors(sectors);
    let mut partition = Partition(file);
    partition.seek(SeekFrom::Start(0))?;
    fatfs::format_volume(partition, options)?;
    std::fs::rename(unfinished, path)
}
