# The screen on the printer

A printer may have a small touch screen of its own, for whoever stands in front of it. It
needs nothing else: no other computer, and no app. For a panel on the wall or on the bench,
take a tablet with the app; it does everything, and there is no other program for it.

**It has not been on a real display yet.** What is on it has been looked at and pressed in
the simulator, with the same program that draws it on the chip.

## What it does

- How hot everything is, what is being made, how much of it is done and when it will be.
- Pause, carry on, give up (which it asks about once more).
- Leads through changing the filament, one step at a time, with the roll's name to write on
  it. The next roll is picked from those that the printer knows, or by what it is and its
  colour. How much is on a new roll is not asked: say so in the app, or it is not counted.
- With several places for filament ([which](shop.md#several-filaments)), shows a dot for each, and asks
  which one before it leads through a change.
- Asks what has to be asked: whether the bed is empty, how a print came out, whether the
  filament has really run out.
- After a power cut, asks whether the print goes on, and if so leads through that.
- **Stop** is there whenever anything is on or moves, and takes one tap.

The words are the app's. Files, printers and settings are left to the app.

**A new printer shows the QR code** that a phone sets it up with, so it needs no printed
label, and beside it how that goes: that it hears the phone, joins the Wi-Fi, or that the
password was wrong. It stays lit for that. The code has a secret in it, as a label would.
So the device hands it out only while it has no owner. A printer without a screen still needs the label.

**Whoever has lost their phone** taps the **?** at the top, which is there whenever nothing is on, also if the
buttons are locked. That shows a code for a new phone, which then asks for the [backup code](../home-safe/docs/protocols/recovery.md).
There is no secret in this one: it says which printer this is, and sets nothing up.

A button does something when the finger leaves it, so that sliding off it does nothing. What
has just appeared cannot be pressed for a third of a second. Lists close by themselves after
a minute, and after ten minutes with nothing to do and nobody there it goes dark. The first
tap then only wakes it.

**Who may press.** Anybody who stands there, as with any printer. "Buttons on its screen" in
the printer's menu in the app turns them off, for a school or a shop. Stop still works.

## Try it

```sh
./try-it.sh fast
```

It is at <http://localhost:8080/screen>, to press with the mouse.

## Which one

320 by 240 pixels, with an **ILI9341** for the display (SPI) and an **FT6336** for the finger
(I²C). They are sold as one module, 2.8 inches, with 14 pins, for about 11 dollars; for
example [Elecrow's](https://www.elecrow.com/2-8-ips-spi-lcd-capacitive-touch-module-ili9341-driver-240-320-resolution.html).
Not one with an XPT2046: that is for a pen, and is not supported.

| Module | Chip |
|---|---|
| VCC | 5 V, if its maker says so; its signals have to be 3.3 V |
| GND | ground |
| LCD_CS | GPIO0 |
| LCD_RST and CTP_RST, both | GPIO48 |
| LCD_RS | GPIO37 |
| SDI | GPIO58 (TX0 on WeAct's board) |
| SCK | GPIO47 |
| LED | GPIO59 (RX0 on WeAct's board) |
| CTP_SDA | GPIO2 |
| CTP_SCL | GPIO3 |
| SDO, CTP_INT, SD_CS | nothing |

Without one, leave the pins alone. The printer looks for it once, when it is switched on.

To try first:

1. Before the module is connected: is there more than 3.3 V on any of its signals? The
   chip does not survive that.
2. Does it light up? Then the finger's chip was found.
3. Is black white and white black? Change `SCREEN_INVERTED` in `firmware/src/board.rs`.
4. Is it upside down, or are red and blue swapped? Change `SCREEN_WAY`.
5. Does a finger press what is at the opposite side? Change `on_screen`.
6. Does a phone read the QR code? Its squares are half a millimetre. If the colours are
   wrong (3), it will not.

## How it is made

`crates/hs-screen` knows how the printer stands and what a finger did, and says what is on
the screen: boxes and letters, not pixels. Those are made four rows at a time, only while they
are sent, as a whole picture is 150 kB. Each such band has a mark by which it is known, and
only those that have changed are sent. A figure that changes is a few milliseconds of the bus.

`firmware/src/screen.rs` sends it, on the core with the network, and in the time that is
left. The motors are on the other core. Nothing on the screen can hold up either.

A test goes through 672 screens, with long names and everything that a printer can ask, and
fails if a word is cut off, two things overlap, or a button is too small for a finger.

The QR code is made by [qrcodegen](https://github.com/nayuki/QR-Code-generator), three pixels
a square. A test in Chrome reads it off the screen's pixels with another reader
([jsQR](https://github.com/cozmo/jsQR)), and sets the printer up from there.

The letters are [Inter](https://github.com/rsms/inter), under the
[SIL Open Font License](../crates/hs-screen/font/OFL.txt), and for Japanese those of
[Noto Sans CJK](https://github.com/notofonts/noto-cjk), under the same.

## In another language

Under ⋯ in the app somebody can choose what the screen says things in: English, or [one of eight others](../words/README.md). As long as no
person has checked how that is translated, the screen says so to whoever is there first, and goes back to English with one press. If
everything is off, the reason is there in both.

## The one that a Prusa has

A CORE One or an L that PrintSpool drives [in place of Prusa's firmware](prusa.md) has a screen of 480 by 320 pixels, a knob and
something that feels a finger, all on its main board. They work as above, only larger, and nothing is to be connected.

- **The knob:** turn it, and what it would press has a frame. Press it, and that is pressed. The first turn or press only shows
  where it is. It begins at what one most likely wants, and never at **Stop**, which is all the way to the left.
- **What the printer asks** by itself is there too, as in the app: whether the screws of the bed are out, which hotend it has, how
  the belts swing.
- `[display]` with `lcd_type: ili9488` and `[gt911_touch]` in the settings, as with the Klipper that is on that board. Any other
  display on a printer's own mainboard stays dark.

It is drawn by Klipper's own commands for that display: what is of one colour as rectangles, and letters by how much of each pixel is
ink. All of a screen is some 10 kB like that and there in 0.3 s; then only what is new is drawn. That waits while anything else is
to be said to the board, and while the board is about to stop its motors by itself. A print comes out the same with it.

**Not tried on a real one.** In the simulator Klipper's code for boards is told the same, and what its display then shows is compared
pixel by pixel (`crates/hs-screen/tests/front.rs`). What only a real one shows: whether the colours are right, whether the knob
turns the right way round, and whether a finger is where it is said to be. What is written to the touch chip about the panel is left as
Prusa's firmware has it.
