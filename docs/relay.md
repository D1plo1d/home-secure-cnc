# Printers that keep their maker's firmware

A Snapmaker, a Bambu Lab or a Prusa moves itself well enough. What it lacks is a queue of your own, and a
door that is not open to everybody on the Wi-Fi. A **relay** is an ESP32-S31 beside the printer,
with PrintSpool's queue and app on it. It gives the printer files and says when to print them, the
way the printer's maker lets others do that. **Nothing on the printer is changed**: unplug the
relay, turn the printer's settings back, and it is as it was.

**Nothing of this has met a real printer or run on a chip.** What was tried is under
[Tried with](#tried-with).

## Two ways to the printer

| | USB cable | Your Wi-Fi |
|---|---|---|
| For | Snapmaker U1, and other printers with Moonraker whose USB socket takes a network adapter | the same, Bambu Lab, and Prusa's CORE One family |
| How | the relay is the printer's network adapter, and the only thing on the other end ([home-safe's `usb-cable.md`](../home-safe/docs/usb-cable.md)) | the relay speaks to the printer's address, or one of Prusa's comes to the relay |
| Who else reaches the printer | nobody, **once its own Wi-Fi is off** | whoever is on the Wi-Fi, as before |
| Whether the printer reaches the internet | no | if your router lets it |
| Printers for each relay | one | four, with the one on the cable |

What the Wi-Fi way does protect is the way from you to the relay, from wherever you are. It does
not protect the printer from what is beside it on the network. Moonraker, as the U1 comes with it,
does as anybody there says, unsealed. Bambu Lab's ask for the access code, sealed, and the relay
checks that the printer has the certificate which Bambu Lab gave to that serial number.

**Prusa's come to the relay by themselves**, as they otherwise go to Prusa Connect. All of it is
sealed (TLS 1.2). The app makes a key and a certificate for each printer, and the printer takes
only that one for the relay; the relay takes only who says the printer's 20 letters for the
printer. Both get to the printer on a USB stick. So neither somebody on the Wi-Fi nor a wrong
address gets anywhere. What stays open is the printer's own web page, PrusaLink, unless you switch
it off on its screen; and somebody on the network can keep the relay's door busy, so that the
printer does not get in.

**Bambu Lab's cannot be on the cable**: nobody has found that any of them takes a USB network
adapter.

## Setting one up

Flash a board ([`relay/README.md`](../relay/README.md)), set it up like any Home Secure device, and
pick the printer in the app. It asks for nothing that it could know, and for the nozzle it makes no
guess.

- **Snapmaker U1, cable**: plug it in, and switch off the printer's Wi-Fi.
- **Snapmaker U1, Wi-Fi**: its address.
- **Bambu Lab**: switch on *LAN Only* and then *Developer Mode* in its network settings. That
  costs its cloud and the Handy app until both are off again, and Bambu Lab gives no support
  for it. Then its address, its access code and its serial number.
- **Prusa CORE One, One+, L and L+**, also with the INDX or an MMU3: the app saves two files,
  `prusa_printer_settings.ini` and `connect.der`. Put them on the printer's USB stick, choose
  *Settings, Network, Prusa Connect, Load Settings* on its screen, and switch *Connect* on. Then
  delete them from the stick. It is in Prusa Connect or here, not in both. The stick stays in: files
  to print go there. The relay has to keep its address on the network, since the printer looks for it there;
  if it gets another one, the app says so and makes a new pair of files.
- **Another with Klipper**: anything with Moonraker, by its size and what your slicer calls it.

Files come from the slicer that the printer's maker has, as G-code, `.bgcode` or `.gcode.3mf`. The relay
matches them by the model and the nozzle that is written in them, and by the filament.

## What is written down about one

```ini
[relay]
speaks: bambu            # or moonraker, or prusa
way: network             # or cable
host: 192.168.1.40       # an address or a .local name; nothing on the cable
serial: 01P00A000000001  # Bambu Lab's
code: 12345678           # its access code, or Moonraker's API key if it asks for one
port: 23456              # Prusa's: where the printer comes to this device; `host` is this device then
key: …                   # Prusa's: what belongs to the certificate, 32 bytes in hexadecimal
certificate: …           # Prusa's: what the printer knows this device by, DER in hexadecimal
files: card              # Bambu Lab's: how a file is named to it, card or ftp
size: 256, 256, 250
nozzle_diameter: 0.4
```

`web/printers/relay.json` has the models, sizes and nozzles, out of OrcaSlicer's profiles
and PrusaSlicer's (`relay.py`). How a Bambu Lab is told what to print was compared with
[ha-bambulab](https://github.com/greghesp/ha-bambulab), which many people use. How one of Prusa's
is, was read in [its firmware](https://github.com/prusa3d/Prusa-Firmware-Buddy), 9.2.0.

## How it works

| | |
|---|---|
| `crates/hs-relay` | a printer as a `Drive` of the queue, and the three languages. No I/O |
| `crates/hs-shop/src/reach.rs` | the settings |
| `web/shop-app/relay.js` | setting one up, and taking the G-code out of a `.gcode.3mf` |
| `web/shop-app/bgcode.js` | making text of Prusa's `.bgcode`, pictures and all |
| `relay` | the firmware |
| `tools/printers` | real servers to try it with |

- A file goes from the card to the printer in pieces and is never whole in memory. For Bambu Lab's
  the relay packs it into a `.gcode.3mf` as it passes.
- **Moonraker**: asked once a second how it stands. **Bambu Lab**: MQTT for that and for what to do,
  FTP for the file, both over TLS 1.2. **Prusa**: a WebSocket that the printer opens; it says how it
  stands every few seconds, and asks for the pieces of a file that it wants, the end first.
- A job counts as begun when the printer says that it prints the file of that name, and gets
  5 minutes for that. Every job has a name that no other has.
- If the relay goes off, the print goes on. Afterwards it asks the printer what has become of it.
- **Several filaments**, each from its place ([how](shop.md#several-filaments)). What is in an AMS or
  the heads of a U1 or in the tools of a Prusa with the INDX or an MMU3 the printer says, as far as it
  knows, and otherwise somebody says it in the app. A Bambu Lab is told where each comes from with the
  print, in both of the ways that Bambu Studio says it (`ams_mapping`, and `ams_mapping2`, which the
  newer ones go by), a Prusa too (`tool_mapping`), and the U1 just before it
  (`SET_PRINT_EXTRUDER_MAP`).
- **A Bambu Lab's holder together with its AMS** goes if somebody agrees to it for that part, as Bambu
  Studio allows it on all of these: at each change to or from the holder the printer waits for a
  person to pull the one filament out, or to push the other in. The app passes on which.
- **Another printer with Klipper** is asked what it has: print heads (`extruder1` and so on), or the
  places of a changer, by its macros `T0`, `T1` and so on. What is in them it does not say, so somebody
  says it in the app. Klipper has no word for where a filament comes from. So the relay changes the
  numbers in the file's lines while that goes through (`T1`, `M104 T1`, `EXTRUDER=extruder1`), and the
  file on the printer is another one than in the queue. Lines of macros are left as they are. **A file
  that hands such a number to a macro** (`START_PRINT TOOL=1`, `T0_TEMP=215`) is not sent elsewhere:
  each filament has to be where the slicer has it, and that is what is asked for. A file that names
  none begins with the first.
- What somebody starts at the printer's own screen is left alone, and the queue waits.
- *Stop everything now* switches a printer with Klipper off. The U1's Moonraker does not take that
  over HTTP, so it is sent as `M112`, which Klipper hears between two lines. Bambu Lab's and
  Prusa's have nothing like it: there it stops the print. **It is no emergency stop.** Use the printer's own switch.

## What it does not do

- What Happy Hare and the like know of what is in a changer, on other printers with Klipper.
- Of Prusa's: only the CORE One family was looked at. The MK4, the XL and the MINI speak the same, but
  nobody has checked their settings here. They say no layers, only how far they are. What the printer
  asks on its screen is shown in the app, and answered at the printer. Its chamber, its filament
  sensors and leaving out one of several parts are for its screen, too.
- Several filaments one after the other on a Bambu Lab's holder, without an AMS, which newer firmware of
  theirs can do.
- Bambu Lab's with two nozzles (H2D, H2D Pro, H2C, X2D), and the A2L: how to say which nozzle prints, or
  which place of the A2L's AMS lite feeds it, is not worked out.
- Other Snapmakers (2.0, J1, Artisan) speak something else.
- Slicing in the app for these printers, their and their cameras.
- Files stay on the printer: its storage has to be cleared there from time to time.
- A printer that gets another address on the Wi-Fi has to be told in the app, unless it has a
  `.local` name. Have the router keep the address.
- Bambu Lab may change what its printers take with any update. None of it is theirs officially.

## Tried with

`tools/printers/run.sh` runs `crates/hs-relay/tests/printers.rs`, and with
`node tools/shop-sim/relay.mjs …` behind it the whole flow in Chrome, with

- a real Moonraker, and once by hand Snapmaker's own from the U1's published source. Klipper behind it is
  made up (`klippy.py`);
- a real Mosquitto and a real vsftpd that wants the session of the first connection on the second,
  as Bambu Lab's do. Certificates are of a made-up maker, and the printer behind them is made up
  after [OpenBambuAPI](https://github.com/Doridian/OpenBambuAPI) (`bambu.py`);
- a Prusa that is made up after its firmware (`prusa.py`), with one tool and with eight, also from
  nothing in Chrome (`tools/shop-sim/prusa.mjs`). By hand once: the encryption library out of Prusa's
  firmware 9.2.0, set up as it is there, connects to the relay, takes the app's certificate for the
  address that is in it, and refuses it for another.

And the USB adapter with a real Linux in an emulator, in home-safe.

**To try first on real ones**, next to the printer and with a small file: whether the U1 takes the
relay for its network adapter and gives it enough power; whether a Bambu Lab takes the
`.gcode.3mf` that the relay packs; pause, go on, stop; a print in two colours whose places are not in the file's order;
and pulling the relay's plug in the middle. On a Prusa: whether *Load Settings* takes the two files, how long the first
connection takes, and an INDX print with the tools that the app chose.
