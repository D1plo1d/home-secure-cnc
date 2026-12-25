# What printers say to each other

Everything that the app says to a printer, that printers of a group say to each other and agree
on, and that a device keeps across a restart, is [protocol buffers](https://protobuf.dev) by one
schema: [`proto/shop.proto`](../proto/shop.proto). So printers whose firmware is not the same
age can share a queue, and an update can be taken back without the device forgetting its printer.

| | |
|---|---|
| Rust, on the device | `crates/hs-wire`: the types, made from the schema |
| The app | `web/shop-app/messages.js`: the same for JavaScript |
| What reads and writes them | Home Secure's own: `home-safe/crates/hs-proto`, and `home-safe/web/bootstrap/www/proto.js`, which `crates/hs-shop-app/build.rs` puts into the app |
| The slicer's release | `web/slicer/pack.py` reads one, `examples/release.rs` in `crates/hs-shop-device` writes it |

What a device tells the app of how things stand is JSON inside of an `Answer`, or an event:
there things have names, and what is new is passed over just the same.

It costs little next to bytes laid out by hand, as they were until PR #29: a printer's hello is
292 bytes in place of 287, the record of a part 61 in place of 53, and the firmware 42 kB larger,
1% of its slot. (With `prost` on the device it was 121 kB.)

## Changing it

After a change `cargo run -p hs-wire --example make` makes the types again; a test fails if they
are old.

1. **Something new gets a number of its own.** Older devices pass it over, and newer ones find
   nothing there: 0, no text, none. That has to mean "as before". Where nobody having said it is
   not the same as 0, make it `optional`.
2. **A number is never used again**, and never changes its type or what it means. What is not used
   any more is taken out with `reserved` in its place.
3. **What must not be passed over** needs one of these:
   - Of a file (`Needs`): raise `Needs.version` in the files that have it, and `VERSION` in
     `crates/hs-shop/src/group.rs`. A printer that is older does not make them, and says so.
   - Of all that printers say to each other: raise `VERSION`, and `LOWEST` to the oldest that
     this one can still do with. Printers that have none in common say nothing but hello, and the
     app says which of them to update.
   - Of a record that a group agrees on: begin its key with another letter than `q`, as those are
     read also by devices that say nothing to each other.
4. **What goes into a record** (`Sheet`, `Tally`) goes straight into it, not into a message that
   is in it. A device that changes a record writes back what it does not know at that place.
5. **What is signed or has its hash taken** (`Release`, a `List`) is passed on as the bytes that it
   came in, and never written anew for that: the same message can be written in several ways.

CI compares the schema with the one on `main` (`buf breaking`), and fails if a device from before
would misread it. What something means it cannot see.

## Home Secure's own messages

What a browser asks of any device, and what devices say to each other beneath all this, are
protocol buffers too, by Home Secure's schemas (`home-safe/proto/app.proto` and `cluster.proto`).
The two meet in two places, where the one carries the other as bytes: the app's requests to a
printer come behind the byte `60`, and a `Packet` is Home Secure's `machine` message.

The same code reads and writes both. Its types here own what is in them
(`home-safe/docs/protocols/app.md`, "A product's own messages"), as most of it is kept.

Devices of the group all need Home Secure's cluster protocol 4 (December 2026). One from before
is there, but nothing that it says is heard: all printers of a group are updated together, this
one time.

## Between devices

Home Secure sees to who is of the group, seals each packet and may lose it
(`home-safe/docs/protocols/cluster.md`, "A machine's own"). What is in one is a `Packet`, 1100
bytes at most:

- `hello`, every five seconds and whenever something changes, one for each machine. Its first
  three fields say which versions a device speaks and what it is called, and stay as they are for
  good.
- `event`, for the app of the other device, as JSON.
- `question` and `answer`, in as many packets as it takes, asked again until the answer is there.
  The one question that there is hands on a request of the other device's app, as the bytes
  that it came in, so that the device between them need not know it.

What the group agrees on are Home Secure's records, `Sheet` and `Tally`; what a package is made of
is a file, a `List`.
