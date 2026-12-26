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
- On the other core, what the machine needs to go on with is sent before any picture. While
  something is printed, pictures take 1 MB a second at most.
- The chip encrypts them with its own hardware.
- The camera is off while nobody watches and nothing is filmed.
- A time lapse waits for nothing. A picture that is not there in time is left out, and the
  card is written a few kilobytes at a time, in between. If the card is full or fails, the
  print goes on and there is no time lapse.

What the two cores do to each other by way of the memory that they share has only been
estimated. It is one of the things to measure first: whether pulses ever run dry with
somebody watching.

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

A power cut loses the time lapse of the print that it ends.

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
