# Slicers

A printer's app does not slice. It has a slicer do it, which is a page of its own in one file,
and says all that it has to say to it through a small interface with a
[semantic version](https://semver.org). So

- a slicer can be newer than the printer's firmware, and firmware newer than its slicer;
- any slicer that speaks the interface can take the place of the one that is there;
- no slicer reaches the printer, the queue or the network but through that interface.

Four come with this: Cura (`web/slicer`) for what is printed, one for laser cutters
(`web/cutter`), which cuts and engraves drawings, one for [mills](mill.md) (`web/mill`), and one for
[circuit boards](board.md) (`web/board`), which a mill cuts and a needle puts parts on. A fifth
page has the same interface and slices nothing: it reads STEP files (`web/step`).

## Which slicers run

A slicer says the oldest version of the interface that it can do with. Firmware says which
versions its app has (`INTERFACES` in `crates/hs-slicer`, now 1.6.0): the newest that it knows of
each major version that it still speaks. A slicer runs if the app has **the same major version,
and at least the minor and patch that the slicer needs**.

| The app has | It runs slicers that need | and not |
|---|---|---|
| 1.0.0 | 1.0.0 | 1.0.1, 1.1.0, 2.0.0 |
| 1.4.0 | 1.0.0 to 1.4.0 | 1.4.1, 1.5.0, 2.0.0 |
| 1.4.0 and 2.1.0 | 1.0.0 to 1.4.0, and 2.0.0 to 2.1.0 | 2.2.0, 3.0.0 |

So a slicer should ask for no more than it needs, and may use what is newer if it is told on
opening that the app has it. Raise, in `INTERFACES` and in the heading below,

- **the patch** when the app does better what this document said already, or this says it more
  clearly;
- **the minor** when something is added that a slicer can pass over: a message, a field, a kind of
  machine;
- **the major** when a slicer that did right by the old one would no longer: something is taken
  away, renamed, means something else, or has to be answered. The app can go on speaking the old
  one beside it, and firmware that stops doing so leaves those slicers behind.

What a slicer does not know it passes over; the app answers what it does not know with an `error`.

**The versions so far.** 1.0.0 was the first. 1.1.0 has [many parts at once](#many-parts-at-once),
`can`, `keep` with a `machine`, and `tools`, `scale` and `laser` of a machine. 1.2.0 has
[reading other files](#reading-other-files), and what a mill needs: `spindle` of a machine, `stock` and
`thick` in `on`, and `does` with depths and with layers. 1.3.0 has machines with a `needle`, and `at`. 1.4.0
has `sees`: which cameras a machine finds its way by. 1.5.0 has `places` and `shares` of a machine, and `byHand` in
a wish. 1.6.0 has `rests` of a machine.

## Which slicer a printer has

There is one for each thing that they do: what prints, what mills, what reads files, what cuts with a
laser, what makes circuit boards, and one that does nothing and is **the lists**: 617 printers for the
[setup](setup.md) and 13,616 filaments by barcode (`Role` in `proto/shop.proto`). All of this is the same for
each of them. None is in the firmware, which would have no room for them, but only the releases that it was
built with (`hs_slicer::RELEASES`), to know what to ask for: 4.1 MB in all.

**With an SD card** the printer keeps them on it, for everybody who uses it. They get there in any of
these ways, whichever is first:

- **When it is flashed**: [`flash-it.sh`](../firmware/README.md#flashing) puts them there from the files in this
  repository, or fills a card in a computer. They are plain releases (below) in the directory `PRINTSPL` of the
  card, called `PRINTS.SLI`, `MILLS.SLI`, `READS.SLI`, `CUTS.SLI`, `BOARDS.SLI` and `LISTS.SLI`. When the printer starts
  it takes in those that are signed and newer than what it has, a piece at a time and not while something is
  being made. They stay there.
- **From another printer** that shares its queue.
- **From the app**, which gets what is missing from where it is published when it is opened, begins with the
  lists, and gives it to the printer while nothing is being made. Whoever needs one before that has it at
  once: the browser does not wait until it is on the card.

**Without a card** the printer keeps none of them and only remembers which there are. Each browser gets
one from where it is published once, and keeps it.

**Without a card and without the internet** the app has a printer of the same group that has one lend it. If
there is none, it says what to do so that it is there the next time. Printers can be
set up without the lists, by saying more about them, and a barcode that is not known can be told what it is.

**Where they are published** is this repository's `main` on GitHub, which any browser may read. If that does
not answer, it is jsDelivr, which has copies of what is on GitHub (`HS_SLICER` changes where). A person can
also choose a file.

- **A newer one** is offered under *Slicer* in a printer's menu. The app looks for it when
  somebody opens that, and at no other time. The other printers that share its queue take it
  from there. The old one is used until the new one is here, and then removed.
- **Newer firmware** may have been built with a newer slicer, and then gets that the same way.
  A slicer that is newer than what the firmware was built with stays.
- **Another slicer** is chosen as a file. That stays the one printer's matter.

A printer takes a slicer only if

1. it runs with the interface that the firmware's app has,
2. it is signed with the key that the firmware's own releases are signed with, and
3. it is a newer release of the slicer of that name, or there is none yet.

Without 2 or 3 the app asks, and the **owner** can have it all the same; other people who may
use the printer cannot. Without 1 nobody can. A device of the same group is believed: its people
have done all that.

**The printer looks at the signature, also when only the browser is to have the file**: the app shows it the
record and the signature (`offer_slicer`), and opens nothing that it does not say yes to. It has the key,
and the app is from there too. Before that the app checks that the file has the SHA-256 that the record says.
So GitHub, jsDelivr and whoever is on the way there can keep a file back, and not change it. What the app
gets by itself has to be signed; only for a file that a person has chosen the app asks.

The browser keeps each by its SHA-256 (`kept` and `keep` in Home Secure's
`docs/protocols/app.md`), and the printer says which one is wanted. So it comes from the printer
once, and again only when the printer has another. The browser checks what it kept.

**What a signature is worth here.** Firmware built without `HS_RELEASE_KEY` trusts Home Secure's
development key, which is public: whoever may use such a printer can sign a slicer for it. The
file in this repository is signed with that key as well, until there is a release key.

## The file

```
file    = length[2] ‖ record ‖ signature[2420] ‖ pack
record  = a `Release` of proto/shop.proto
pack    = length[4] ‖ page, by gzip ‖ rest
```

The lengths have the highest byte first. `major`, `minor` and `patch` in the record are the
oldest interface that the slicer can do with. The `length` in front of the record counts the signature too, which is ML-DSA-44 for the context
`home-secure-cnc/slicer/v1`. A newer release has a higher `serial`; `version` is for people. The
`pack` in it is what devices call the pack (`hs_shop_device::name_of_pack`). The page is an HTML
document with all that it needs in it. What is in the `rest` is the slicer's own business.

```sh
cd crates/hs-shop-device
cargo run --example release -- <prints, mills, reads, cuts, boards or lists> <major.minor.patch> <serial> <name> <version> <pack> <file>
```

makes a file out of a pack, signed with the key whose seed is in the file `HS_RELEASE_SEED`, or
else with the development key.

`role` in the record says what it is for. Cura's is `web/slicer/releases/1.0/cura.slicer`, the mill's
`1.2/mill.slicer`, the laser's `1.2/laser.slicer`, what reads STEP `1.2/step.slicer`, the one for circuit boards `1.3/board.slicer` and the lists
`1.2/lists.slicer`, where `1.0` is the major and minor version of the
interface that it needs. Once it needs a newer one it goes to a directory of that name, and the
last one that needed less stays where it is, so older firmware goes on finding the newest that it
can do with. The app looks in its own version first, and then in each minor below. `web/slicer/pack.py release cura` makes it after any change to `web/slicer`, `release mill` after one to
`web/mill`, `release laser` after one to `web/cutter`, `release board` after one to `web/board`, `release lists` after one to `web/slicer/cura/printers.json.gz` or `web/filament`, `release step` as [`web/step/SOURCE.md`](../web/step/SOURCE.md) says, and
`web/slicer/update.sh` after one to [cura-wasm](https://github.com/D1plo1d/cura-wasm). CI checks
that it is of what is in the source.

## The interface, version 1.6.0

The page runs in `<iframe sandbox="allow-scripts">`, over the whole of the app. Its content
security policy allows its own scripts and styles, WebAssembly, and workers, pictures and fonts
from `blob:` or `data:`. It has no network, no storage and no cookies.

Once it is loaded the app sends it one message, with a port:

```js
window.postMessage({ homeSecureSlicer: "1.6.0" }, "*", [port])
```

That is the version that the app has, of the major version that the slicer needs. Everything else
goes through the port. The app says

| | |
|---|---|
| `{ pack, size }` | the next bytes of the `rest`, a `Uint8Array`, and how many there are in all; `pack: null` after the last |
| `{ failed }` | the rest will not come, and why |
| `{ open: "models", machines, models }` | somebody wants to print these: a list of `{ name, data }`, STL, OBJ or 3MF, or for a laser SVG and DXF, or for a mill all of these but 3MF, or what there is of a circuit board: Gerber and drill files, an archive of them, lists of parts |
| `{ open: "jobs", machines, models, jobs }` | make G-code of all this: [below](#many-parts-at-once) |
| `{ open: "read", machines, models }` | make models of these: [below](#reading-other-files) |
| `{ open: "profile", machine, machines }` | somebody wants to change how things are sliced for the machine of that number |
| `{ models }` | more of them, while it is open |
| `{ machines }` | something about them has changed, while it is open |
| `{ answer, value }` or `{ answer, error }` | to what was asked with that number; `error` is a sentence for people |
| `{ sent, part }` | of the file sent under that number, so much is on the printer: 0 to 1 |

`open` may come before the pack is there, and again after the slicer has closed: the frame is
kept. The slicer says

| | |
|---|---|
| `{ opened: true, can }` | it has heard `open`. Within 20 seconds, or the app takes it away. `can` is a list of what it can be opened for; without it, `["models", "profile"]` |
| `{ closed: true, say }` | it is done; the app is seen again, and may show a sentence |
| `{ ask, send: { name, data, machines } }` | put this G-code on the printer, a `Uint8Array`, for these machines by number (none: any). The answer is the file's number |
| `{ ask, queue: { name, copies, parts } }` | print it. A part is `{ name, copies, files, wish }`: the numbers of files that are each one way to make it, and a wish of `{ kind, colour, machine, byHand }`, all of which may be left out. With several filaments the file says which ([`shop.md`](shop.md#several-filaments)), and `byHand` that somebody changes them who knows that |
| `{ ask, keep, machine }` | keep this text for the machine of that number, or else for the one that `open: "profile"` was about. It is given back as `profile`, and to no other slicer but the laser's, the mill's and the one for circuit boards, which share one: each leaves alone what is not its own |
| `{ doing }`, `{ shown }`, `{ made }` | after `open: "jobs"`: [below](#many-parts-at-once) |

`ask` is a number that the slicer chooses, a new one each time. Files can only be queued by the
slicer that sent them, and while it is open.

A machine is found by its place in the list:

| | |
|---|---|
| `name`, `model` | what people call it, and what it is |
| `kind` | `printer`, `mill`, `laser` or `needle`, and there may be more. A slicer passes over what it cannot do |
| `tools` | all of those that it is, if it has several tools: `["printer", "laser"]` |
| `spindle` | of a mill: the most turns a minute, 0 if nobody said |
| `needle` | of a machine with one: `{ turns, vacuum }`, whether a motor turns it and whether its vacuum can be switched |
| `sees` | of a mill or a needle: `{ up, down }`, whether it finds its way by a camera that looks up at the needle, and by one beside the needle or the spindle: [`docs/board.md`](board.md) |
| `at` | of a mill or a needle that knows where it is: where the tool is now, from its zero, in mm: `[x, y, z]` |
| `scale`, `laser` | of a laser: the number behind `S` that is full power, and `{ type }`, `diode` or `co2` |
| `cura` | the name of its definition in Cura, `custom` if it has none there, or empty |
| `size`, `min` | how far it goes, and from where, in mm: `[x, y, z]` |
| `area` | what there is to print on, in mm, if that is less |
| `round` | the radius of a round bed in mm, if it is one |
| `belt` | how far its belt goes on after a print, in mm, if its bed is a belt; its frame then leans by 45° |
| `nozzle`, `finest` | the nozzle, and the thinnest layer, in µm |
| `heat` | the hottest that the nozzle and the bed may be, in °C; 0 for none |
| `loaded` | what is in it, if known: `{ kind, colour, called }`, such as `PLA`, `#2f6fc4`, `blue` |
| `places` | if there are several that filament comes from: a list of `{ name, loaded }`, such as `Head 2` |
| `rests` | how warm its bed stays when a print has waited for 10 minutes, in °C, but never warmer than the print has it: 0 if it goes off, 1000 for as warm as the print has it |
| `shares` | all of those end in one nozzle, as with a changer; otherwise each has its own |
| `idle` | it is doing nothing now |
| `profile` | the text that this slicer has kept for it, or empty |

### Many parts at once

`open: "jobs"` is how an [assembly](assembly.md) is sliced. Nobody looks at the slicer meanwhile: the
app keeps it out of sight and shows how far it is. `models` is as above, and a job is

| | |
|---|---|
| `id`, `name` | what the app calls it, and what people do |
| `model` | which of the `models`, by its place |
| `count` | how many are needed |
| `turn` | how it lies on the bed: nine numbers, a matrix by rows, in front of a point |
| `with` | jobs that say the same here, and have the same `on` and `settings`, may share a bed or a sheet. Without it each copy is one by itself |
| `on` | the ways to make it, each a `{ machine, kind }` with a kind of filament, or `{ machine, sheet, size }` with the name of a sheet and how large one is, or for a mill `{ machine, stock, thick, size }` |
| `settings` | what the assembly says: `layer` (mm), `infill` (%), `walls`, `supports`, `brim`; or `does`, what to do with each layer of a drawing by its name, or else by its colour: `cut`, `mark`, `area`, `none`, and for a mill also `["pocket", 3]` and `["mark", 0.5]`, with how deep |

The slicer sends each file with `ask`, `send`, as ever: one for each way that needs one of its own.
What it queues it does not say itself, as the app has more to say of it. While it is at it, it says

| | |
|---|---|
| `{ doing }` | how much of it is done, 0 to 1 |
| `{ shown }` | `true` if it has to ask a person something, and is to be seen; `false` when it knows |
| `{ made: { parts, left } }` | that is all, right before `closed` |

A part of `made` is one bed or sheet: `{ name, copies, files, holds }`, with `holds` a list of
`{ job, count }`. `left` is what it could not do: `{ job, why, machine }`, for all of its ways without
a `machine`, and `why` is `size`, `left out` by a person, or a sentence.

A slicer that has no `jobs` in `can` answers `open` as before. The app then says that it has to be
updated.

### Reading other files

`open: "read"` has files made into models that every slicer can take: each of the `models` is
`{ name, data }`, for now a STEP file. Nothing is seen of it. It says `doing` as above, and at the end

    { made: { models: [{ name, bodies: [{ name, colour, triangles }] }], left: [{ name, why }] } }

`triangles` is a `Float32Array` of nine numbers for each, in mm, `colour` is `#2f6fc4` or empty, and a body
has the name that it has in the file. `left` is what could not be read, with a sentence for people.

What the G-code should say so that the queue knows what it needs is in
[`shop.md`](shop.md) ("What a file needs").
