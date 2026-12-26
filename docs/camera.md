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
at several printers of a group. `crates/hs-shop-device` (`Through`), and
`tools/shop-sim/through.mjs` for the test in Chrome.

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
