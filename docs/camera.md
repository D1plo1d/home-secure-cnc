# The camera, and time lapses

A printer can show what a camera sees, live in the app, and make a time lapse of every
print. The camera is a USB webcam that is plugged into it, or one of Home Secure's own, which
stands wherever it likes. **None of it has run on a chip or with a real camera yet.** It has been watched in
the simulator, whose camera draws what the motors' pulses made and encodes that as a real
one does.

## What it does

- **Camera**, on the printer's card in the app: the picture while somebody looks, with
  Pause and Stop under it.
- **Time lapse of every print**, a switch that is off at first: a picture as each layer begins,
  up to 400 of a print, kept on the SD card. In **Time lapses** they are watched as a
  video, saved as an MP4, and deleted. The printer keeps its last 40.
- Printers that share a queue know each other's time lapses, and keep copies of them as
  they do of files. So one can still be watched when the printer that took it is gone.

## Which camera

The camera compresses its pictures itself: the chip has not the power for it. H.264 is what
to look for: 1080p at 30 pictures a second in about 500 kB a second. Nearly every other
webcam makes JPEGs, which work at up to 720p and take many times that. More in Home
Secure's guide (`home-safe/docs/usb-camera.md`).

It goes on the ESP32-S31's own high-speed USB pins, straight, without a hub, and needs 5 V.

An ESP32-P4 with a sensor is such a webcam too, with Home Secure's camera firmware: 1080p in
H.264, and a picture for a time lapse at the moment that it is asked for. The cable goes from
its high-speed USB port to the printer's, and it needs no network and no setting up
(`home-safe/docs/camera.md`).

## A camera of its own

Home Secure's own camera (`home-safe/docs/camera.md`) is a device by itself: an ESP32-P4 with a
sensor, say. Under **Camera** in the printer's menu its owner picks which one looks at the
printer, with one tap. It has to be in the list on that phone, and on.

- **It joins the printer's group, but only helps** (`home-safe/docs/protocols/cluster.md`). It has
  no vote and is no printer, so no print ever waits for it, and it goes on recording to its
  own card as before.
- **Live**, the phone gets the picture from the camera itself. The printer has nothing to pass
  on, and so nothing to lose by it. Whoever looks has to be let in by the camera too.
- **For a time lapse** the printer asks it for a picture as each layer begins, and gets that one
  only (`home-safe/docs/protocols/look.md`): some 130 kB for each layer. The time lapse is the
  printer's, on its own card, like any other.
- If it is off, out of reach, or switched off in its own app, the printer says so, prints on,
  and leaves the pictures out.

It counts instead of a webcam that is plugged in, until **None** is picked. One camera can look
at several printers of a group. `crates/hs-shop-device` (`Cameras`), and
`tools/shop-sim/through.mjs` for the test in Chrome.

## Cameras that a machine finds its way by

A machine that puts parts on circuit boards, or cuts one from both sides, can have one or two more:

| | Looks | For |
|---|---|---|
| the one that **looks up** | from the jig at what hangs on the needle | every part: it is turned and moved until it hangs right, and what is no good part is dropped |
| the one **beside the needle or the spindle** | down | the marks on boards, the holes in tapes, and the holes in a board that was turned over |

What a job does with them is in [Circuit boards](board.md#by-sight). **All of it was tried on drawn pictures and
machines that are not there, and none of it with a real camera, a real lens or real parts.**

**Nobody has to have the app open.** The pictures never get to a phone for this. Who looks at them is

- **the camera itself**, if that is one of Home Secure's own on an ESP32-P4: it looks at what comes from the
  sensor, and tells the machine nothing but where something is (`home-safe/docs/protocols/look.md`);
- **the machine's own ESP32-S31**, for a webcam that is plugged into it: on the core with the network, while the
  machine stands still. The motors' core has no part in it. It reads JPEGs and nothing else, so a webcam that
  makes H.264 as well is asked for JPEGs meanwhile, until a minute after the last look. One that makes nothing but
  H.264 cannot do this, and the machine says so.

There is one USB port, so of two cameras one is a device of its own at least, and both are if a board of the
printer's own has the port ([`boards.md`](boards.md)). `bench/device` counts what a look
takes: 1280 x 720 dots, read and searched, about 100 million instructions for a part, which on the S31 should be a third to half a
second. The job waits for that long, several times for each part.

**What to buy.** It has to be sharp from a few centimetres, which most webcams are not: a small board with a lens
that is turned by hand and then stays. People who build such machines with OpenPnP use ELP's USB100W03M, 720p and
MJPEG, with a lens of 6 to 8 mm looking down and a shorter one looking up, and advise against endoscopes. Not tried here. No
autofocus: once it is set up nothing may move. Light from all round, and always the same.

### Setting one up

**⋯ → Camera that looks up at the needle**, or **Camera beside the needle** (or the spindle). Pick it, and then

1. have it see a dark round dot on white paper, hung on the needle for the one that looks up. For the other the
   paper lies on the jig, and the tip of the needle has to touch the dot first and say so;
2. say how wide the dot is.

The machine does the rest by itself in a minute: it tries how large the dot is in the picture, goes some
millimetres each way, turns the needle by quarters, and works out from that which way and how far a dot in the picture
is on the machine, and what the needle turns about. If something cannot be right it says what: a camera that is
not straight, a needle that turns the wrong way round, a dot of another size.

**Check one camera against the other**, with both there: the needle picks up a flat part, has it looked at from
below, puts it back, and has it looked at from above. That is better than anybody sees where a tip is. If no
motor turns the needle, as on a RetroPopulator, this is needed: without turning nothing else says where the
needle is in the picture.

It is kept with the machine. When a camera has been moved, or makes pictures of another size, it has to be done again.

Code: `crates/hs-shop/src/sight.rs` works out where the machine goes, `crates/hs-shop-device` (`Cameras`, `Sight`) gets the
pictures looked at, and `home-safe/crates/hs-see` looks. `crates/hs-shop/tests/sight.rs` has the real controller
and the real eye put parts on boards that lie crooked, and `tools/shop-sim/sight.mjs` does so in Chrome.

## The print goes first

- **The core that moves the motors has nothing to do with it.** Not a byte of a picture
  passes through it, and it takes nothing that the camera's side could hold.
- **The next 256 kB of the job are always in memory**, between the two cores (`hs_cnc::Ahead`):
  five seconds of the finest curves, and minutes of most prints. While they run short, no
  picture is sent. So the core with the network may be busy with pictures, a slow card or a
  browser that connects, and the head does not wait for the next line.
- While something is printed, pictures take 1 MB a second at most.
- The chip encrypts them with its own hardware.
- The camera is off while nobody watches and nothing is filmed.
- A time lapse waits for nothing. A picture that is not there in time is left out, and the
  card is written a few kilobytes at a time, in between. If the card is full or fails, the
  print goes on and there is no time lapse.

### Does it stutter?

Checked on a computer, in three parts:

- **The network's core may stop for seconds.** `tools/motion-sim/tests/stalls.rs` holds it up for
  a quarter of a second every second and for three seconds now and then, during a print of 1500
  short lines a second. The motors do exactly what they do without. With only the few kilobytes
  that the motion holds itself, 0.4 seconds were enough to have the head stand still in the
  middle of a line; that is what it was like before.
- **The motors' core has time left.** Some 70% of it goes to the worst job there is, and video on
  the other core makes that 5% more ([how that was found](motion.md#in-cycles-beside-a-core-that-streams-video)).
- **The network's core has time left.** 500 kB of H.264 a second take about a twentieth of it for
  reading the camera and encrypting, going by [counted
  instructions](../home-safe/docs/device-timings.md), and Wi-Fi comes on top of that.

What this cannot show is how the real chip's memory, its Wi-Fi driver and a real camera get on.

### What to look at on a real board

Start a print with short lines, and open the camera on two phones. If the printer could not
keep up, it says so when it is tapped in the app: how often the head waited for the file, or
that fewer than 4 of the 12 milliseconds of steps were left (`waits` and `least` of its
`live`). Should the steps ever run out, everything goes off and the chip restarts.

## The moment of a picture

A picture is taken as the first line of a layer begins. Then Z has just gone up, and the head
is where the layer starts, which slicers choose alike on every layer. So in the film the head
stays about where it is while the print grows under it.

It is the motion that says when, not the file, which is read well ahead of it
(`Status::laying`). A layer begins where the file says so (`;LAYER:` or `;LAYER_CHANGE`), and in
one that does not, where something is laid down at another height than before.

The picture is some 50 ms late: the camera has to hear of it, and to look. A webcam that makes
H.264 and does not make a key frame when it is asked for one can be later, by as long as it
takes to the next. One that makes JPEGs never is.

## Where time lapses are

A picture is one that needs no other: a JPEG, or a key frame that the camera is asked for.
They are written to files of 2 MB while the print goes on, and copied into one afterwards.
That file is a film as Home Secure has them (`home-safe/docs/protocols/pictures.md`), of 32 MB
at most, and is encrypted on the card as all files there are. Devices know it by a name that
has its key in it, like a job's file. Others hold copies of it that are sealed, and of no use
to a device that has not been told the name.

Which there are is in a file of its own, the *list*. What that is called is in the printer's
memory, and for a group in the record `l` and the device's 8 bytes. Every device of the
group fetches the lists, and asks for copies of all that is in them. The film itself is
fetched when somebody opens it.

A power cut loses the time lapse of the print that it cuts short, also if that goes on: half of
one is not begun.

The app makes the video (`home-safe/web/film/film.js`): H.264 goes into it as it is, and
JPEGs are encoded by the browser.

## Try it

```sh
./try-it.sh fast
```

It has a camera that makes H.264. With `SHOP_CAMERA=640x360x8xjpeg` in front it is one that
makes JPEGs. Code: `crates/hs-shop/src/lapse.rs`,
`crates/hs-shop-device`, `firmware/src/main.rs`, and `tools/shop-sim/camera.mjs` for the test in
Chrome.
