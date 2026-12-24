# Slicers

A printer's app does not slice. It has a slicer do it, which is a page of its own in one file,
and says all that it has to say to it through a small interface with a
[semantic version](https://semver.org). So

- a slicer can be newer than the printer's firmware, and firmware newer than its slicer;
- any slicer that speaks the interface can take the place of the one that is there;
- no slicer reaches the printer, the queue or the network but through that interface.

The one that comes with this is Cura (`web/slicer`).

## Which slicers run

A slicer says the oldest version of the interface that it can do with. Firmware says which
versions its app has (`INTERFACES` in `crates/hs-slicer`, now 1.0.0): the newest that it knows of
each major version that it still speaks. A slicer runs if the app has **the same major version,
and at least the minor and patch that the slicer needs**.

| The app has | It runs slicers that need | and not |
|---|---|---|
| 1.0.0 | 1.0.0 | 1.0.1, 1.1.0, 2.0.0 |
| 1.3.0 | 1.0.0 to 1.3.0 | 1.3.1, 1.4.0, 2.0.0 |
| 1.3.0 and 2.1.0 | 1.0.0 to 1.3.0, and 2.0.0 to 2.1.0 | 2.2.0, 3.0.0 |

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

## Which slicer a printer has

The file is on the printer's SD card, or in memory without one, as a file of the DHT like
something to print. The firmware does not have it, only the release that it was built with
(`hs_slicer::RELEASE`), to ask others for.

- **A printer without a slicer** takes one from any other device of its owner that has it. The
  first is given it by the app, when somebody first drops a model: from this repository's
  `main` (`HS_SLICER` changes where), or a file that a person chooses.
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

The browser keeps the slicer by its SHA-256 (`kept` and `keep` in Home Secure's
`docs/protocols/app.md`), and the printer says which one it has. So it comes from the printer
once, and again only when the printer has another. The browser checks what it kept.

**What a signature is worth here.** Firmware built without `HS_RELEASE_KEY` trusts Home Secure's
development key, which is public: whoever may use such a printer can sign a slicer for it. The
file in this repository is signed with that key as well, until there is a release key.

## The file

Numbers have the highest byte first. A text is its length[1] and UTF-8.

```
file    = length[2] ‖ record ‖ signature[2420] ‖ pack
record  = 02 ‖ major[2] ‖ minor[2] ‖ patch[2] ‖ serial[4] ‖ SHA-256 of the pack[32] ‖ reference[68] ‖ name ‖ version
pack    = length[4] ‖ page, by gzip ‖ rest
```

`major`, `minor` and `patch` are the oldest interface that it can do with. The
`length` in front of the record counts the signature too, which is ML-DSA-44 for the context
`home-secure-cnc/slicer/v1`. A newer release has a higher `serial`; `version` is for people. The
`reference` is what devices call the pack (`hs_shop_device::name_of_pack`). The page is an HTML
document with all that it needs in it. What is in the `rest` is the slicer's own business.

```sh
cd crates/hs-shop-device
cargo run --example release -- <major.minor.patch> <serial> <name> <version> <pack> <file>
```

makes a file out of a pack, signed with the key whose seed is in the file `HS_RELEASE_SEED`, or
else with the development key.

Cura's is `web/slicer/releases/1.0/cura.slicer`, where `1.0` is the major and minor version of the
interface that it needs. Once it needs a newer one it goes to a directory of that name, and the
last one that needed less stays where it is, so older firmware goes on finding the newest that it
can do with. The app looks in its own version first, and then in each minor below. `web/slicer/pack.py release` makes it after any change to `web/slicer`, and
`web/slicer/update.sh` after one to [cura-wasm](https://github.com/D1plo1d/cura-wasm). CI checks
that it is of what is in the source.

## The interface, version 1.0.0

The page runs in `<iframe sandbox="allow-scripts">`, over the whole of the app. Its content
security policy allows its own scripts and styles, WebAssembly, and workers, pictures and fonts
from `blob:` or `data:`. It has no network, no storage and no cookies.

Once it is loaded the app sends it one message, with a port:

```js
window.postMessage({ homeSecureSlicer: "1.0.0" }, "*", [port])
```

That is the version that the app has, of the major version that the slicer needs. Everything else
goes through the port. The app says

| | |
|---|---|
| `{ pack, size }` | the next bytes of the `rest`, a `Uint8Array`, and how many there are in all; `pack: null` after the last |
| `{ failed }` | the rest will not come, and why |
| `{ open: "models", machines, models }` | somebody wants to print these: a list of `{ name, data }`, STL, OBJ or 3MF |
| `{ open: "profile", machine, machines }` | somebody wants to change how things are sliced for the machine of that number |
| `{ models }` | more of them, while it is open |
| `{ machines }` | something about them has changed, while it is open |
| `{ answer, value }` or `{ answer, error }` | to what was asked with that number; `error` is a sentence for people |
| `{ sent, part }` | of the file sent under that number, so much is on the printer: 0 to 1 |

`open` may come before the pack is there, and again after the slicer has closed: the frame is
kept. The slicer says

| | |
|---|---|
| `{ opened: true }` | it has heard `open`. Within 20 seconds, or the app takes it away |
| `{ closed: true, say }` | it is done; the app is seen again, and may show a sentence |
| `{ ask, send: { name, data, machines } }` | put this G-code on the printer, a `Uint8Array`, for these machines by number (none: any). The answer is the file's number |
| `{ ask, queue: { name, copies, parts } }` | print it. A part is `{ name, copies, files, wish }`: the numbers of files that are each one way to make it, and a wish of `{ kind, colour, machine }`, all of which may be left out |
| `{ ask, keep }` | after `open: "profile"`: keep this text for the machine. It is given back as `profile`, and to no other slicer |

`ask` is a number that the slicer chooses, a new one each time. Files can only be queued by the
slicer that sent them, and while it is open.

A machine is found by its place in the list:

| | |
|---|---|
| `name`, `model` | what people call it, and what it is |
| `kind` | `printer` or `mill`, and there may be more. A slicer passes over what it cannot do |
| `cura` | the name of its definition in Cura, `custom` if it has none there, or empty |
| `size`, `min` | how far it goes, and from where, in mm: `[x, y, z]` |
| `area` | what there is to print on, in mm, if that is less |
| `round` | the radius of a round bed in mm, if it is one |
| `belt` | how far its belt goes on after a print, in mm, if its bed is a belt; its frame then leans by 45° |
| `nozzle`, `finest` | the nozzle, and the thinnest layer, in µm |
| `heat` | the hottest that the nozzle and the bed may be, in °C; 0 for none |
| `loaded` | what is in it, if known: `{ kind, colour, called }`, such as `PLA`, `#2f6fc4`, `blue` |
| `idle` | it is doing nothing now |
| `profile` | the text that this slicer has kept for it, or empty |

What the G-code should say so that the queue knows what it needs is in
[`shop.md`](shop.md) ("What a file needs").
