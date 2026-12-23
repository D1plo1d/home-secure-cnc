# The shop

`hs-shop` is a workshop of 3D printers and CNC machines: which files there are,
what they need, what there is to make, and which machine makes what next. The app
is `web/shop-app`. It took ideas from PrintSpool (packages of parts), and no code.

## What a file needs

A file is read as it arrives. From the slicer's comments (PrusaSlicer,
OrcaSlicer, Bambu Studio, SuperSlicer, Cura) and from the moves themselves come:
printer or mill, model of machine, size, layer height, nozzle, material,
temperatures, filament, time, spindle speed, number of tools. Nobody types these
in.

## From a model

The app takes models (STL, OBJ, 3MF) as well as G-code, and slices them itself, in
the browser: `web/slicer`, with Cura ported to WebAssembly
([cura-wasm](https://github.com/D1plo1d/cura-wasm)). The device gives the app the
slicer when somebody has a model, about 600 kB, so it works without the internet
and there is no other server to trust. Models never leave the browser.

- What is loaded is chosen already, and the layers that are usual for the nozzle.
  All of Cura's settings are behind "More settings".
- Each machine says which of Cura's printers it is (`StationConfig::cura`), or
  `custom` for one that Cura does not know. Its size, nozzle, bed and model are
  what the machine says, whatever Cura thinks. Filament is 1.75 mm.
- Each printer has a **slicing profile** (`StationConfig::slicing`): the layers it
  usually prints, and whatever a person changed of Cura's settings for it. It is
  changed in the printer's menu, under "Slicing profile". What is chosen for one
  print goes on top.
- It is sliced once for every printer that could make it. Printers that would get
  the same G-code share one file. The files go into one part, each with the
  machines it was sliced for, so the queue still picks the first free machine, and
  each makes its own. A printer that cannot make it is left out, with the reason.
- Models that do not fit together are spread over several beds, each a part of one
  package. Which kind of machine they are laid out for is the one that needs the
  fewest beds.
- A skirt that would run off the bed is left out.
- It uses one core. More would need shared memory, which browsers only give to
  pages that are isolated from all others, and Home Secure's page is not: signing
  in with a pop-up would stop working.

G-code is large: about 6 MB for a finely curved part 60 mm high. It has to fit
where the files are kept.

## Where files are kept

On the device's SD card, if there is one. Home Secure keeps them there, sealed so
that no other device can read them, beside whatever else is on the card
([how](https://github.com/D1plo1d/home-safe/blob/main/docs/protocols/card.md#a-machines-files)).
The card has to be FAT16 or FAT32, as those up to 32 GB are sold; larger ones have
to be formatted as FAT32 first.

| The card | Files | The queue |
|---|---|---|
| is in | on it | kept in the device's flash; whole after a restart |
| was never there | in memory, 8 MB in all | forgotten at a restart, and the app says so |
| is missing at a start | in memory | what was on the card is put aside until it is back, or until a person gives it up |
| is taken out, or fails | none | what is being made from it stops, nothing is begun, and all of it is there after a restart with the card in |

A device looks for a card only when it starts. What is loaded in each machine is
always kept. After a restart, files that nothing in the queue uses are removed.

What can be kept of a queue is 16,000 bytes, about a hundred files; past that the
app says that the queue is full.

## Packages

A package is one thing made of parts, each in some number: a lamp of one base and
two arms. Several of a package are made one after the other, so that the first is
whole as early as can be.

A part may have several files, any of which will do. The app puts the same part
sliced for different models of machine together as one part that any of those
machines can make.

## Who makes what

Each free machine takes the first part in the queue that it can make as it is. A
machine is free when it has nothing to do **and a person has said that its bed is
clear**: nothing starts by itself on a bed that may have something on it.

A machine can make a part if it is of the right kind and model, the part fits,
its layers are not too thin for it, the nozzle is the same, it gets hot enough,
and the right material is on. If only the material is wrong, and no other machine
has it, one machine asks for it. If nothing here could ever make it, the queue
says why.

A mill's job waits for a person to clamp the stock and set the zero.

When something is done, the person who takes it off says how it came out. If it
did not, it is made again. Something that failed, or that was given up, waits for
a person instead of trying again by itself.

## Changing the material

The app walks a person through it, a step on the screen at a time: warm up, push
the old out, take it away, warm up for the new, push it in, load, look whether it
is clean. The machine does what it can by itself. The same way serves in the
middle of a print, when filament runs out or a file asks for a change; the print
then goes on by itself.

## Requests

The app's requests are Home Secure's request `60` (`hs_device::Machine`), then:

| Request | | Answer |
|---|---|---|
| Everything | `00` | JSON |
| New file | `01` ‖ length[4] ‖ name ‖ perhaps the machines it was sliced for[4], a bit each | number[4] |
| Piece | `02` ‖ file[4] ‖ at[4] ‖ bytes | |
| All there | `03` ‖ file[4] | what it needs, JSON |
| Add a package | `04` ‖ copies[2] ‖ name ‖ count[1] ‖ parts | number[4] |
| Change a package | `05` ‖ package[4] ‖ `00` remove, `01` put back, `02` ‖ place[2], `03` ‖ copies[2], `04` ‖ held[1] | |
| Change a part | `06` ‖ package[4] ‖ part[4] ‖ `00` try again, `01` ‖ copies[2], `02` ‖ wish, `03` one more | |
| Bed is clear | `07` ‖ machine[1] ‖ came out well[1] | |
| Command | `08` ‖ machine[1] ‖ command (`read_command` in `api.rs`) | |
| Material | `09` ‖ machine[1] ‖ `00` ‖ material: load, `01` done my part, `02` more, `03` leave it, `04` ‖ material: in there already, `05` ‖ resting[1] | |
| Read | `0a` ‖ file[4] ‖ at[4] | up to 32 kB |
| The slicer | `0b` ‖ at[4] ‖ name | length of the whole[4] ‖ up to 32 kB, of a file compressed with gzip (`hs_slicer::part`) |
| Give up the queue on a card that is not in | `0c` | |
| Set up a machine | `0d` ‖ machine[1] (`ff` for a new one) ‖ name ‖ model ‖ Cura's name ‖ profile ‖ settings, the last two with a length[2] | `00` ‖ machine[1], or `01` ‖ section, key and why, with bars between |
| Take a machine away | `0e` ‖ machine[1] | |
| A machine's settings | `0f` ‖ machine[1] | text |
| What a barcode is on | `10` ‖ code[8] ‖ perhaps a material, to remember | the material, or nothing |

A part is copies[2] ‖ name ‖ wish ‖ count[1] ‖ files[4 each]; a wish is material ‖
machine[1] (`ff` for any); a material is kind ‖ colour. Texts have their length[1]
in front; numbers are big endian. The answer starts with `00` done, `01` not
understood, or `02` ‖ why not, in words for programs. Twice a second each machine
says how it stands, as JSON: `{"rev", "i", "live"}`; when `rev` changes, the app
asks for everything again.

## Printers with a device each

Here one device has all the machines, which is how the simulator shows a whole
shop. With a device in each printer, each keeps its own `Station`, and the queue
has to be shared. Home Secure's cells have what that takes: data that merges
(`cell/` keys, and `cell/dev/<device>/` keys that only that device writes), a
leader, and jobs handed out exactly once. The rules above stay the same; what is
missing is:

- the queue as records of the cell's store, which is 3.5 kB now and too small;
- the files, which each device has on its own card, sent between devices;
- a way for a device to claim a job, as a user can;
- the app making a fleet of several devices.

## Not built yet

The above; weight left on a spool; several spools in one printer; printing with
several filaments at once.
