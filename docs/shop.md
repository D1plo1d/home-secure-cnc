# The shop

`hs-shop` is a workshop of 3D printers and CNC machines: which files there are,
what they need, what there is to make, and which machine makes what next. The app
is `web/shop-app`. It took ideas from PrintSpool (packages of parts), and no code.

## What a file needs

A file is read as it arrives. From the slicer's comments (PrusaSlicer,
OrcaSlicer, Bambu Studio, SuperSlicer, Cura) and from the moves themselves come:
printer, mill or laser, model of machine, size of what is laid down or cut, layer height, nozzle, material,
temperatures, filament, time, spindle speed, number of tools and what they are called. Nobody types these
in.

## From a model

The app takes models (STL, OBJ, 3MF, STEP) as well as G-code, and slices them itself, in
the browser: `web/slicer`, with Cura ported to WebAssembly
([cura-wasm](https://github.com/D1plo1d/cura-wasm)). The app gets the
slicer when somebody has a model, 1.4 MB: from the device's SD card, which works without the
internet, or if there is no card from the browser, which has got it once. There is no other
server to trust. Models never leave the browser.
[Where the slicer is](#where-the-slicer-is) says how the device came by it.

- What is loaded is chosen already, and the layers that are usual for the nozzle.
  All of Cura's settings are behind "More settings".
- For a laser it takes drawings (SVG, DXF) in place of models ([`laser.md`](laser.md#from-a-drawing)).
- For a mill it takes both, and has a slicer of its own ([`mill.md`](mill.md)).
- An **assembly** is a file with many models and drawings, and how they go together. All of them are
  sliced at once ([`assembly.md`](assembly.md)).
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
- For a printer with a belt, models lie one behind the other along it, and are sliced
  at 45°. The same models can be sliced for beds and for belts at once.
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

What can be kept of a device's own queue is 64,000 bytes, with its settings: some two hundred files; past that
the app says that the queue is full. Of one that is shared see
[below](#printers-with-a-device-each).

## Where the slicer is

It is too large for the firmware and changes on its own, so it is a file on the SD card, and so are the
lists of printers and filaments. `flash-it.sh` puts them there together with the firmware, or the app does
that when it is first opened, or another printer. Without a card each browser gets them from where they are published, and keeps them. A newer
one needs no new firmware. [`slicer.md`](slicer.md#which-slicer-a-printer-has) has all of it, and how another slicer can
take its place.

## Packages

A package is one thing made of parts, each in some number: a lamp of one base and
two arms. Several of a package are made one after the other, so that the first is
whole as early as can be.

The queue counts what each of them has (`sets`), and a print is for one of them from the moment it is
begun: the lowest that lacks it. It says so when it is done, "put it with Lamp no. 2 of 3". What turns
out badly later is taken off the one that it was for, and made again for that one.

A package that came from an assembly keeps that file (`book`) as long as it is in the queue, for the
instructions, and says of each bed which parts of it are on it (`pieces`).

A part may have several files, any of which will do. The app puts the same part
sliced for different models of machine together as one part that any of those
machines can make.

## Who makes what

Each free machine takes the first part in the queue that it can make as it is, so what
is moved to the top is made next. With more printers than one group has, that holds for
all of them ([`fleet.md`](fleet.md)). A
machine is free when it has nothing to do **and a person has said that its bed is
clear**: nothing starts by itself on a bed that may have something on it. Only a
belt clears itself: it goes on until what was made has fallen off, and takes the
next. What went wrong there, a person looks at first.

A machine can make a part if it is of the right kind and model, the part fits (on a
round bed that is without the corners),
its layers are not too thin for it, the nozzle is the same, it gets hot enough,
and the right material is on. That can be one of up to eight (`any`), each a kind, a colour and
perhaps a finish, and a colour can be allowed to be somewhat off (`near`). If only the material is wrong, and no other machine
has it, one machine asks for it; or none does, if the part is only for machines that have it on
already (`as_loaded`), and it waits. If nothing here could ever make it, the queue
says why.

A mill's job waits for a person to clamp the stock and set the zero, and a laser's for one to
lay the sheet in and stay with it ([`laser.md`](laser.md#in-the-queue)). One for a machine with a needle
waits for the boards and the tapes to be laid in ([`board.md`](board.md)).

One machine can have several tools ([how](laser.md#beside-a-print-head-or-a-spindle)). It takes
files for each of them, one after the other: its prints begin by themselves, and its cuts wait.

When something is done, the person who takes it off says how it came out. If it
did not, it is made again. Something that failed, or that was given up, waits for
a person instead of trying again by itself.

## Changing the material

The app walks a person through it, a step on the screen at a time: warm up, push
the old out, take it away, warm up for the new, push it in, load, look whether it
is clean. The machine does what it can by itself. The same way serves in the
middle of a print, when filament runs out or a file asks for a change; the print
then goes on by itself.

## Several filaments

A machine has one or more **places** that filament comes from, each with a roll of its own:

| Machine | Its places |
|---|---|
| a printer with one print head | one |
| with `[extruder1]` to `[extruder3]` | its print heads |
| with a changer (an MMU, an ERCF and the like) | one for each of the macros `T0`, `T1` and so on that its settings have |
| a Snapmaker U1, or a Bambu Lab, behind a relay | what the printer says: four heads, or the slots of its AMSs and the holder |
| another with Klipper, behind a relay | its print heads, or one for each of its macros `T0`, `T1` and so on |

A file says which filaments it prints with: their numbers behind `T`, what each is and its colour
from the slicer's comments, and how much of each by what its moves push. Before it begins, each
gets a place. The colour in the file counts here, somewhat off (`near`, 100 unless said
otherwise), as nobody's red is the slicer's. If nothing suits, somebody picks another colour for
one of them, under the package's ⋯ (`each`). Two that are the same come from one roll if there
is no second. What is missing is asked for one after the other: "Load red PLA, in Head 1".

Which number of the file is which place the machine hears before it begins (`hs_cnc::Feeds`), so
nothing has to be sliced again. In the file's own lines `T1`, `M104 T1` and `EXTRUDER=extruder1`
become those of that place. **Lines of macros are left as they are.** A file that hands such a number
to a macro of one's own, as in `START_PRINT TOOL=1`, therefore gets each filament from where the slicer
has it, and nowhere else (`Needs::tied`), but for the U1 and Bambu Lab's, which see to that
themselves. Where there is a choice, that place comes first for any file.

**With one place, by hand.** A file with three filaments does not suit a printer with one print
head, and the queue says so. "Change them by hand, 14 times" lets it print there all the same:
at each change it waits, says which one is next, and leads through it like any change. A roll that
was on before in that print is taken for the same again. A printer never does that without being
told, as it would wait for somebody all the time. Those with their maker's firmware cannot, but
for a Bambu Lab's holder beside its AMS: "Use the holder: up to 14 changes by hand". Without that
yes, and wherever a slot of the AMS will do, what is on the holder stays out of such prints.

Each metre comes off the roll that it came from. Printers of before this leave files with
several filaments to others.

**After a power cut** such a print goes on as others do
([how](machine.md#after-a-power-cut)). Where one nozzle serves for all, the app and the printer's
screen say which filament has to come out of it before somebody has it carry on.

**Slicing for several** is in the app too, with *Colour* among the buttons of a model. A model is all of one
filament, has one for each of its parts, or has others painted on it with a brush. What is loaded comes first, and then the usual colours;
each has a kind of its own, so one can be PLA and another PETG. The layers are shown in those
colours. The file is for printers with room for all of them, if there are any, or else for those where somebody
changes them, and how often is said above "Print it", so nobody asks again.

- With a head for each, a small tower (20 mm) is printed beside the models, where each head gets going.
- With a changer 140 mm³ of each filament go into the tower after each change, which is what PrusaSlicer takes
  for one. How wide that makes it goes by the layers and by how many filaments there are, up to a third of the bed.
  The first filament is chosen once the nozzle is hot and the printer has homed, and not before anything
  else as Cura does it.
- By hand there is no tower: whoever changes it has pushed out what was left.
- All of that can be changed under "More settings" (*Dual Extrusion*).
- The tower gets a place where there is room. If there is none, the models are laid out anew, and if that does
  not help either, the app says so.
- On a belt the tower lies beside the models, as long as they are, and is half round. It begins with a point and
  gets wider with each layer, so it starts ahead of them: with two filaments and layers of 0.2 mm by 44 mm. That takes about
  10 g more than on a bed.

**What a 3MF file knows** is taken as it is (`web/slicer/threemf.js`): its parts and where they are, which filament
each is of, what is painted on them, and where the filament changes with the height, as PrusaSlicer, Bambu Studio and
OrcaSlicer write it, and the colours of the format itself and of Cura. What touches in it stays one thing. Parts that change or
block something in it do so here too. If a file has more than eight colours, the nearest of eight are used, and the app
says so. Holes that one part makes in another are left out, as Cura does not know them, and the app says that too.

**Settings in a 3MF file** are somebody's to choose from. "From the file: 9 settings used, 7 left out" opens a list with a
switch for each, the file's value and what it would be otherwise. Only those that differ are there.

| | at first |
|---|---|
| About the part: layers, walls, infill, supports, brim or raft, seam, ironing, fuzzy skin | on |
| The same for single parts, and for blocks that change something within them | on |
| Pauses, layers of different height, painted supports and painted seams | on; painted supports only if the file has supports at all |
| About the printer and filament: heat, fans, retraction, speeds, acceleration, width of lines, compensation | off, as they were made for another printer |
| What has no match in Cura or that this printer cannot do | listed, with the reason |
| Start, end and any other G-code | listed, and never used: such lines can move the head anywhere and tell the printer that it is elsewhere, which gets around its limits |

What somebody changes on the screen counts before what the file says. If another file is added to a bed with something on it, its
settings are off, as they count for the whole bed. With another kind of filament the file's heat and fans go off again. Settings about the
printer count for every printer that takes the job, and the list says which those are. PrintSpool's own firmware holds heat, speed
and acceleration to the printer's settings, whatever a slicer asks for.

`web/slicer/given.js` has which setting of PrusaSlicer, Bambu Studio and OrcaSlicer is which of Cura's. They do not all mean
quite the same: an angle for supports is measured from the other side, a density of infill makes other lines. Cura's own files say
only what somebody changed, and those that Cura works out from others are listed and not used.

**Pauses** come from the file (PrusaSlicer, Bambu Studio, OrcaSlicer, and Cura's "Pause at height" script) or from somebody who
picks a layer in the view of the layers and presses "Pause after layer 12". Each can have a note, such as "Put in the magnet".
They are put into the G-code that is there already, so nothing is sliced again: `M117` with the note, and `PAUSE` before the
layer begins. The app and the printer's screen then say the note, and what becomes of the bed: after 10 minutes the nozzle goes
off, and the bed stays as warm as the print had it for 24 hours, unless "Bed while a print waits" in the printer's menu says
something else. Once it has gone off they ask whether the print still sticks. A pause goes for everything on its bed. One that a file has at a
height is left out on belts, where layers lie at a slant, and if the model lies on another side than in the file; the app says so.

**Layers of different height** are as PrusaSlicer lays them from the same file, up to 0.8 of the nozzle's width. Everything on a
bed has the same layers, so each is as thin as the most careful of the models there wants it. They are left out on belts, and if
the model lies on another side.

**Painted supports and seams** are painted here as in the file, and count as if somebody had painted them here. Two things are
other than in Cura, which leaves a thin rim of supports where there are to be none, and has seams only at corners of a wall: here
a seam goes to the middle of what is painted if there is no corner.

**Files that fit into each other**, as an inlay does into its plate, are recognised when they are added together: they touch in
many places and are nowhere both. The app shows them as one and asks "Do these belong together?" Then each gets a filament
of its own. "One thing" and "Side by side" stay among the buttons for all files that overlap where their own coordinates put them.

**Not there:** a sensor for each place, as the one there is feels what goes into the first print head, or behind a changer.

### A Palette 2

Mosaic's Palette 2 splices up to four filaments into one before the printer's head, with `[palette2]` as in Klipper: its settings, its
commands (`PALETTE_CONNECT`, `PALETTE_CLEAR`, `PALETTE_CUT`, `PALETTE_SMART_LOAD`, `PALETTE_DISCONNECT`), `printer.palette2`, and the lines
that begin with `O` in a file that was made for it. What it is told, and when, is worked out by the same rules, and compared with Klipper's own
(`tools/klipper/palettes.py`).

- It goes on the USB port, with its own cable. So no webcam is there, and none of the printer's own boards: those are on a CAN bus or a serial
  wire then. Whatever `serial` says, it is this port.
- Files for it have names that end in `.mcf.gcode`. Those in the queue are what its screen has to choose from, and what is chosen there comes first
  in the queue and begins as soon as the bed is free.
- For the queue such a file has one filament.
- **No Palette has been on it yet.** Its serial port is a chip of FTDI's, and that is spoken to as Linux does it.

## A print that was cut short

If the power goes in the middle of a print, or somebody presses Stop, the print can go on
([how](machine.md#after-a-power-cut)). **The printer asks first**, in the app and on its own
screen: "Go on with …?", and what to look at: whether the print still sticks to the bed,
whether anything is in the way, whether there is filament. Until then the nozzle stays
off and nothing moves, but for a nozzle that is still hot (below), for however long. It does
nothing else that could run into the print either, as homing or pushing filament. Somebody can also give it up, and take off what there is.

**The nozzle** goes off the print by itself, before anybody is asked, if the power is back so
soon that it is still hot ([how](machine.md#after-a-power-cut)). That is the one thing that
moves without a person. The printer looks once, right after it is switched on, so it does not
move later when somebody warms the nozzle by hand.

**The bed** is kept warm meanwhile, so that the print does not come loose: as in any pause
("Bed while a print waits" in the printer's menu), and never hotter than the print had it. It gets
that warm by itself as soon as the power is back, with nobody there, and stays so until somebody has
answered, for 24 hours at most. It does so only after a power cut or a restart: not after somebody
pressed Stop or a heater was at fault, also if the power went after that, nor once somebody has let
the bed cool. If the bed was cold in the print, it stays cold. A printer that feels the power go
looks first how warm the bed still is: if it goes on by itself it does so at once, and if the bed has
got colder by 10 °C or more it stays off until somebody has had a look.

After a power cut that takes **an SD card**, where the file is. Where the print is goes there
too, once a second and when a layer begins (`trail.rs`), so the device's flash does not wear
out. Every record is a block of the card of its own, 4 kB, and outlasts a power cut from the
moment that it is written. 256 of them are a file; then the next file begins, and the last one
goes once there is something in the new one. So there is one that is whole at any moment, also
in the middle of writing (`crates/hs-shop/tests/power.rs` cuts the power after each step of it).
On a full card the print goes on, and what was known last may be out of date or gone.

The job stays this machine's meanwhile, in a shared queue too: no other printer begins on it.
If the power goes again on the way back, or somebody stops there, it can be tried once more.
When a person gives a print up that is running, that is the end of it.

## By itself, or when somebody says so

Each machine either starts on the next thing it can make by itself, or waits for a person
to press Print for each (`by_hand`; the app: "Starting the next print"). By itself is how
it begins.

| | By itself | When I press Print |
|---|---|---|
| A bed | starts once a person has said that the bed is empty | also waits for Print |
| A belt | takes what is done off its end and starts, and needs nobody | keeps what is done until a person has seen it, and waits for Print |

A belt that works by itself starts with whatever is on the roll, as if "Change rolls in a
print" were on: nobody is there to ask before. What is left for a person is a roll that is
empty, a material that nothing in the queue goes with, a print that went wrong, and to say
that the belt is empty after the power was off, as nobody knows what is on it then.

Of a group's machines, one that waits for Print does not hold up others: one that works by
itself asks for material for a job even if the other has it on.

Only belts can clear themselves so far.

## Rolls of filament

A barcode says how much is on a full roll: all 13,616 in the list do, and 1,750 also what
the roll weighs without, for a scale. For others a person says it, or does not, and then
nothing is counted. Weight becomes length by the density that the maker gives, or else by
what most of that plastic have.

What the motor pushes comes off the roll, whatever it is for: prints, loading, cleaning
the nozzle. What it pulls back out goes on again. It is written down every 5 m of
filament and at every change, so a power cut costs 15 g of the count at most.

**A name to write on it.** A roll that comes off gets four letters and digits, none of
which looks like another. Typed in when it goes back on, or picked from the list, it is
the same roll with the same amount left. That works on any printer of the group: the app
finds the device that knows it and hands it on. Each device knows 40; of more than that the
one not used for longest is forgotten.

**Labels.** Whoever has a label printer says how large its labels are, under "Rolls of
filament". From then on a roll that comes off is offered with one: its name, what it is,
and bars to scan in place of typing (an EAN-13 from the range that shops keep for
themselves, `297700` and the name as a number, so no product has it). It goes to the
browser's print screen, or is saved as a picture for a label printer's own app. The page
around the app does that (`lend.js` in `home-safe`), as a device's app may not.

**Too little for a print.** The machine asks for another roll before it begins, and makes
something smaller meanwhile, or leaves it to a machine that has enough. A person can say
to start all the same, once or, with "Change rolls in a print", always: then the print
waits for the next roll when this one is empty. The last 3 m (9 g) are not counted on, as
no roll has exactly what its label says.

**When it runs out.** With a switch that feels filament (`docs/setup.md`), that says so
before the end is in the machine. A wheel that the filament turns says so too, and also
when it hangs on its roll or cannot get through the nozzle; a person then says whether
the roll is empty or it moves again. With neither the print waits when 3 m are left by the
count. Either way it goes on to where the file lays nothing down, if there is one soon
enough, and waits next to the print (`docs/machine.md`, "Pausing"). The nozzle goes
off after 10 minutes; the bed stays warm for a day, as in every pause. An empty roll is
forgotten; if the switch or the count was wrong, the print can carry on with what is in.

Somebody may also just pull the filament out. A printer with a switch notices, and says
what to write on that roll.

A printer with a screen of its own leads through all of this there too
([`screen.md`](screen.md)).

## Time lapses

A printer with a camera can film what it makes ([`camera.md`](camera.md)).

## Requests

The app's requests are Home Secure's request `60` (`hs_device::Machine`) with a `Request` of
[`proto/shop.proto`](../proto/shop.proto) behind it, which says what each does. The answer is an
`Answer`: that it is done, what was asked for, or `refused` and why not, in words for programs.
[`wire.md`](wire.md) is about the format, and how to change it.

A machine is meant by its place in what `look` tells; between devices by its device and the
number that it has there, which stays its own.

Twice a second each machine says how it stands, as JSON: `{"rev", "i", "live"}`; when `rev`
changes, the app asks for everything again.

## Who may do what

Until an admin of the fleet says something about people, a device has an owner, who may
everything. After that everybody has a role, and roles have permissions
(`home-safe/docs/protocols/access.md`). There are these (`crates/hs-shop/src/access.rs`):

| permission | what it is for | members have it |
|---|---|---|
| `printer.look` | see the queue and the printers, and stop one | usually |
| `printer.add` | add things to make | usually |
| `printer.queue` | change what is in the queue, and its order | usually |
| `printer.run` | run the printers, and change filament | usually |
| `printer.take-back` | take work back from other printers, and say that it is not being made | no: both make things twice if that is wrong |
| `printer.settings` | set printers up, labels, the cameras they find their way by, whether the app shows what they see | no |

Admins may everything. A slicer that nobody has signed can only be put on by an admin. A request
that is for another device goes there with who asks, not with what they may: that device
looks it up in its own papers, and knows nobody that they do not name. It believes the device
that passes it on about who is asking, so a printer that somebody has broken into could ask in an
admin's name within its fleet. The app does not show what somebody may not (`TAKES` in
`web/shop-app/app.js`); it is the devices that refuse it.

**A guest can watch one print**, by a link that "Let somebody watch" on it makes: how far it is, about
how long it still takes, on which printer, and what the camera sees while that one is printed. The
pass has the package's key as its `thing`, and `Look` then answers with that alone
(`one_print` in `api.rs`): a guest does not learn that there is anything else in the queue. If another
printer of the group makes it, the app goes over to that one. A camera that is a device of its own is in the link too,
if the phone that makes the link knows it then. The printer tells it which print it is making
(`Looker::works_on`), and it shows itself to that print's guests only meanwhile
(`home-safe/docs/protocols/look.md`). Not to be seen: a print that another group makes, and the time lapse.

**What others can do something about**, by a rule that an admin makes: `printer.done`, and
`printer.failed` if something went wrong, but not if somebody gave it up. **What a code can do**, or
a rule: `printer.again` has one more made of something that is still in the queue. Whoever gives such a code has to be
allowed to add things.

## Printers with a device each

A printer's chip drives one machine, so several printers are several devices. They
share one queue once their owner has said that they work together: "Share the queue
with another printer" in the app of any of them. Home Secure sees to who is of the
group and to what they say to each other (its `docs/protocols/cluster.md`). Whoever may use one of
them can then use them all. A *group* is at most sixteen devices, which agree on what
follows; more than that are many groups with one queue between them:
[`fleet.md`](fleet.md).

**The queue belongs to the group, and not to any one device.** Every device has all of
it. The one that a package was added on can be switched off for good, and the others go
on with it.

What prevents that something is made twice is that they agree first, by more than
half ([how](https://github.com/D1plo1d/home-safe/blob/main/docs/protocols/records.md)):

- What is added is given to the group at once, as a *list*: a file that says what the
  package is made of, with the names of its G-code files and what they need. A small
  record names the list, and says the package's place, how many, and whether it is
  held back. Every device gets the list for itself.
- A part has a record once something has happened to it: how many each device has made,
  and who is making a copy now. A machine with nothing to do takes the first part in
  the queue that suits it, writes itself into that record, and **begins only when more
  than half of the group have that in their flash**. Whoever is second is told that the
  record is not what it was, and looks again.
- **What a machine has claimed stays its own until it, or a person, says how it came
  out**, however long that takes. Nobody can know whether a printer that has gone quiet
  is still printing. "It is not being made" is what a person says who has looked.
- Then the machine gets the file, whole, onto its own card, from any device that has it,
  and begins. From then on it needs nobody, and a printer that loses the network goes on
  printing.
- Files and lists have a name of 68 bytes among devices with the key to them inside.
  Only the group's devices know it. Those with a card keep copies, encrypted, in pieces
  on different ones if a file is large: with three devices of one owner any two can be
  off and the file is still there. `crates/hs-shop-device` joins the shop to Home Secure
  for all this.
- Anything about a package can be changed on any device, while the group can decide.

**A device that is cut off begins nothing that is the group's**, or that it has tried
to give to the group, whether it heard back or not. It goes on with what it was making,
and what is added on it then it makes by itself. When it is back, that is given to the
group too, with what is being made of it.

| When | Then |
|---|---|
| a device cannot be reached | the others go on, if they are more than half; what it was making counts as being made |
| it is back | it says how things came out, and has all that happened meanwhile |
| it never comes back | a person says "It is not being made", and the part is open again |
| it forgot (its power went before it had kept anything) | it sees that it has claimed something it does not make, and gives it back |
| one of two is gone | one of them goes on without the other, and that one waits for it, so that nothing is made twice. The page "Work together" says which. The one that waits goes on too if its owner says so there |
| of three or more, half are gone or more | nothing shared is begun, and the app says why. The owner can have what is left go on without the others, on the page "Work together" |
| so two parts of the group go on apart | something may be made twice. When they are one again, all that both have made and are making counts |
| nobody who can be reached has the file | after a minute at most the machine gives the part back, and leaves that file alone for another |
| there is no room for the file | copies of others are forgotten to make some; if that is not enough, it gives the part back |
| the group's records are full (8 kB: about fifty packages with one part each) | the app says so. Removing what is made gives room |
| a device leaves the group | the queue stays with the others |

**Which of two printers goes on.** With two there is no "more than half" when one is
gone, so one of them, by default whichever came to it first, may go on alone. The owner
can choose which on the page "Work together", under "Advanced". This is rarely needed:

- It matters only while the two cannot reach each other, or one is off. That one goes on
  with the shared queue; the other ends what it is making and begins nothing shared.
- While both are in touch it changes nothing. Neither is faster, gets more to make, or is
  the only one that packages can be added on.
- Pick the one that is more often on, or that is watched. If the one picked is the one
  that is off, the other waits, until it is back or the owner says that it is to go on.
- It can be changed only while both are on and in touch. If one is gone already, the owner
  has the other go on instead, on the same page.
- With three or more there is nothing to choose: whichever are more than half go on.

A machine keeps its number when others of its device are taken away, and no other gets
it: what was sliced for one is never made by another that took its place.

The app talks to one device, and through it to the others (`11` and `12` above), and
shows all of them as one shop (`together` in `app.js`).

`src/agree.rs` is what is agreed on and how it is changed, `src/share.rs` what a device
does with it, `src/group.rs` the other devices.

Tested with up to four devices that are cut off, restarted and robbed of what they had
asked at random, with packets lost: nothing was begun more often than it was asked for,
and in the end every device had all of it made (`crates/hs-shop/tests/group.rs`). With
whole device cores and their real records, two of which were told to go on apart and put
together again (`tools/shop-sim/tests/shared.rs`), and with three simulated devices in
Chrome, two of them switched off (`tools/shop-sim/farm.mjs`). Never on chips, and never
with a real network's delays.

### What devices say

What need not be agreed on they tell each other (`src/talk.rs`), in packets that can be
lost. Every five seconds, and when something changes, a device says hello: its machines,
how they stand, and which part each asks for other material for, so that only one does.
A request that the app has for another device is passed on, asked again until its answer
is there, and not carried out twice. While somebody looks at a device through another
one's app, it also sends that one what its machines say twice a second.
