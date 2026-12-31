# In place of Prusa's firmware

The CORE One+ (also the Gen 2) and the CORE One L+, each with or without the INDX, driven by PrintSpool itself.
The other way, with Prusa's firmware kept, is a [relay](relay.md).

**Tried in simulation only. Do not break the seal of a printer for this unless you can do without the printer.** The aim is that
nothing is lost: everything that Prusa's firmware does on these printers has a line in the table below, which says what is there.

## How it is to go

```
 this chip                xBuddy, the main board              what hangs on it
 PrintSpool   -- USB -->  Klipper, flashed from a USB stick   -- RS-485 --> the INDX head            Prusa's firmware
                          motors, load cell, bed (One)        -- RS-485 --> the extension board      Prusa's firmware
                                                                             chamber, lights, sensors
                                                                             -- CAN FD --> the L's bed  Prusa's firmware
```

- **Only the xBuddy is flashed.** Prusa's bootloader stays on it, and so Prusa's `.bbf` from a USB stick is the way back.
  Its seal, the "appendix", has to be broken for that, and that is for good.
- The head of the INDX, the extension board and the controller of the L's bed keep what they have. So one USB cable is
  enough, nothing else can be flashed wrong, and their own protections stay: the head goes cold by itself if nobody
  speaks to it.
- The Klipper for the xBuddy is that of [coreone-indx-klipper](https://github.com/hyiger/coreone-indx-klipper) (GPLv3),
  which has printed on a CORE One with INDX. What it does for a computer beside it (`klippy`), PrintSpool does.
- For the L there is [another port](https://github.com/JsemOlik/coreone-firmware/tree/coreonel-port) with its measures and
  currents, from a real L+. That one flashes the extension board as well, which is not done here.

- That Klipper has to be built with `PG2` on from the start: through that the extension board gets its power.
- For the reader of spool tags [`xbuddy/add.sh`](../tools/printers/prusa/xbuddy/add.sh) adds a file of PrintSpool's to it before it is
  built: what that reader is told is longer than a message of Klipper. Without it all else is the same.

**The L's bed is on mains power,** and its controller keeps it at the temperature that it was told. What switches it off
when nobody is there any more is Prusa's own: the extension board says to it once a second whether whoever drives the
printer is well, and that goes by a number (`activity`) that has to have changed since. PrintSpool changes it three
times a second, and only from the core that also looks after the heaters. If this chip, the cable or the xBuddy fails, nobody
does, and the controller stops with its fault `HEARTBEAT_MISSING`. In the simulation the bed is off within four seconds. What the
real controller does is not in Prusa's published source. **So before anybody heats an L's bed like this, pull the USB cable
while it heats, next to the plug, and see that it goes off.**

That controller is only listened to after somebody has shown that they know its firmware: the extension board asks for the
SHA-256 of some salt and that firmware, which is in Prusa's `.bbf`. Its owner puts the `.bbf` of the version that the printer had last
on the card of this chip, as `PRUSA/FIRMWARE.BBF`. With another version the extension board would want to flash the controller,
which it cannot from here: the bed stays off, until the printer has been off and the right file is there.

## The main board

**Nobody has done this yet**, neither with the file that is made here nor back again. What is certain is only that the file is built, that it
is one that Prusa's bootloader would take by what Prusa's own tools say of it, and what that Klipper does on a simulated board.

1. Have Prusa's `.bbf` of the version that is on the printer now: it is the way back. With an L or an INDX it goes on this chip's card
   too, as `PRUSA/FIRMWARE.BBF`.
2. `tools/printers/prusa/xbuddy/make.sh one` makes `firmware.bbf`; `one-indx`, `l` or `l-indx` for the others. It wants
   `arm-none-eabi-gcc` 14.2.1, fetches that Klipper at the commit that all of this was tried with, and adds PrintSpool's file. For a printer with an MMU3
   take the one without INDX.
3. With an INDX the image is for an xBuddy of a newer kind (its BOM id is 37 or higher): on an older one the pins of the head's reset and
   of a fan are the other way round.
4. Switch the printer off and break the appendix of the xBuddy, as Prusa describes it for firmware of one's own. That cannot be undone.
5. Put `firmware.bbf` on a USB stick with FAT32, put it into the printer, and switch it on. Prusa's bootloader asks about firmware that is not signed.
6. Take the stick out, connect this chip with the printer's USB socket, and add the printer in the app: "Which one do you have?", then
   CORE One. What comes next is said there.

## Everything that Prusa's firmware does

From `ProjectOptions.cmake` of [Prusa-Firmware-Buddy](https://github.com/prusa3d/Prusa-Firmware-Buddy) 9.2.0: each `HAS_…` that is on for one of these four.
`tools/printers/prusa-features.py` checks that none is missing here. **✓** is there, **part** says what is not, **–** is
not there, **own** means that PrintSpool has its own in its place.

### Moving

| In Prusa's | | Here |
|---|---|---|
| `TRINAMIC`, `15GT_BELTS` | ✓ | TMC2130 on four wires; distances are settings |
| `BURST_STEPPING` | own | how steps are sent ([`boards.md`](boards.md#how-it-works)) |
| `PRECISE_HOMING_COREXY`, `SWITCHABLE_HOMING_CALIBRATION` | ✓ | [X and Y to a step](boards.md): `COREXY_HOME_CALIBRATE` once, and from then on every `G28` ends on the same step. How sensitive the drivers are to be is not found out by itself |
| `CRASH_DETECTION`, `TOOL_CRASH_RECOVERY` | ✓ | [the head runs into something](boards.md#the-head-runs-into-something): stops, homes up there, goes on, and waits for a person after three. If the nozzle of an INDX comes off, the head stops, gets out of the way and waits until it is back in its dock, takes it and goes on. In a dock a crash ends the print |
| `POWER_PANIC` | ✓ | [the power goes](machine.md#a-board-that-says-when-the-power-goes): the nozzle is off the print a moment later, and the print goes on by itself once the power is back, unless the bed got more than 10 °C colder. This chip has to stay on some half a second longer than the printer |
| `PHASE_STEPPING`, `PHASE_STEPPING_CALIBRATION`, `PHASE_STEPPING_SELFTEST` | – | quieter motors, not here yet. The Klipper on the xBuddy has it on that board, where it drives timers of the chip and the drivers' coils straight. In the port that it began in, for a CORE One without INDX, prints are made with it, after several faults that moved the head off its place were found on that printer. With an INDX nobody has tried it, and there it is off. What works out its path and measures the motors is on the computer beside it, and PrintSpool has none of that. Crash detection does not work beside it, there as with Prusa's: it is one or the other |
| `INPUT_SHAPER_CALIBRATION` | ✓ | `SHAPER_CALIBRATE`, with the chip of the next line. Until then it goes by Prusa's numbers |
| `LOCAL_ACCELEROMETER`, `REMOTE_ACCELEROMETER`, `ATTACHABLE_ACCELEROMETER` | ✓ | the one to plug into a One, the L's own (an LIS2DH12, spoken to as an LIS3DH), and the one in the head of an INDX (`[indx_accelerometer]`) |
| `MANUAL_BELT_TUNING`, `GEARBOX_ALIGNMENT` | ✓ | `TUNE_BELTS`: the head shakes, the light flashes as fast, and somebody says when the belt swings the widest. `ALIGN_GEARBOX`. Both ask with buttons in the app |
| `GANTRY_SQUARENESS_CHECK`, `GANTRY_SQUARENESS_FIXTURE` | ✓ | with an INDX: `SQUARE_CHECK` feels how far the head gets into the outermost docks |
| `EXPANSION_JOINTS_GEN_2` | ✓ | `expansion_joints: 2`: the frame of such a bed is warm twice as soon, and up to 85 °C nobody waits for it |
| `MOTOR_CURRENT_PROFILES` | ✓ | `M906 P0` to `P2` with an INDX, and stealth mode for all: `M9150`, and `M9140` for off again |
| `CEILING_CLEARANCE` | ✓ | `ceiling_clearance: 100`: before the bed goes far up again with something tall on it, somebody is asked, once in a print |
| `HEATBED_SCREWS_DURING_TRANSPORT` | ✓ | the L asks once whether they are out |

### Feeling

| In Prusa's | | Here |
|---|---|---|
| `LOADCELL`, `LOVE_BOARD`, `NEXTRUDER` | ✓ | [the nozzle feels the bed](boards.md#a-nozzle-that-weighs-what-it-touches). With an INDX by the cell in its head |
| `PRINT_SHEET_DETECTION`, `UNEVEN_BED_DETECTION` | ✓ | `sheet_point`: after homing for a print the nozzle looks for the sheet where the heatbed has a hole. `uneven_bed: 2`: if the bed leans by more, the app offers to have it hang itself straight: it goes against its end until the motors slip, and is measured again. Prusa's tries that by itself first, as it feels if something is in the way; here somebody has to say so |
| `DOOR_SENSOR`, `DOOR_SENSOR_CALIBRATION`, `EMERGENCY_STOP` | ✓ | [with the door open nothing moves](boards.md#a-machine-that-is-closed), and a print goes on by itself once it is shut |
| `SIDE_FSENSOR`, `SIDE_FSENSOR_INVERTIBLE`, `FILAMENT_SENSOR_ADC`, `FILAMENT_SENSORS_MENU` | ✓ | the one beside the spool, and [the one in the print head](boards.md#filament-on-the-load-cells-chip), once somebody has shown it what it is like with and without filament |
| `FILAMENT_TRACKER` | own | what is left on each roll, and running out while it prints |
| `NFC`, `ANFC` | ✓ | [the tag of a spool](boards.md#tags-of-spools) (OpenPrintTag): what it is, how hot and how much is left come from it, and what is used is written back. The Klipper on the xBuddy needs one more file for that. As with Prusa's not with an MMU3 or an INDX |

### Heat and air

| In Prusa's | | Here |
|---|---|---|
| `LOCAL_BED`, `HEATBREAK_TEMP` | ✓ | the One's bed, and the sensor of the heat break |
| `REMOTE_BED`, `AC_CONTROLLER` | ✓ | [the L's bed](boards.md#boards-of-prusas-behind-the-board) is told how hot to be, watched as any heater, and what its controller says is wrong stops everything |
| `BED_FAN`, `PSU_FAN` | ✓ | `M106 P5`, also by itself (`R A B C`), and noticed if one does not turn |
| `XBUDDY_EXTENSION`, `I2C_EXPANDER` | ✓ | [the board for the chamber](boards.md#boards-of-prusas-behind-the-board), with Prusa's firmware |
| `CHAMBER_API`, `CHAMBER_VENTS`, `CHAMBER_FILTRATION_API` | ✓ | [a machine that is closed](boards.md#a-machine-that-is-closed): `M141`, `M191`, `M147`, `M148`, `M106 P3` and `P4` with `R`, `N` and `G`; all fans go when it is too hot, and then everything that heats is off. The head opens and closes its grille by the lever (`CHAMBER_VENTS`), as a file's `M141` wants it. How long the filter has had air through it is counted, and said when it has 100 of its 600 hours left |
| `HT_HOTEND`, `HOTEND_TYPE_SUPPORT` | ✓ | the hotend for 400 °C is told from the usual one by its sensor once the printer is on, and the app asks once whether that is right: [`hotend.cfg`](../tools/printers/prusa/hotend.cfg). Where the sensor alone does not say it, the fan is on for 8 s: a nozzle that is really hot cools down. If the settings are for the one and the other is there, nothing heats before they are right. Prusa's then heats for 6 s without knowing how hot it gets; here a person says it instead. With the door open and 290 °C the app says not to reach in |
| `HEATERS_SELFTEST_GCODE`, `SWITCHED_FAN_TEST`, `SELFTEST`, `SELFTEST_DEPENDENCIES` | ✓ | `SELF_TEST`: how far X and Y get (not with an INDX, where docks are in the way), how fast each fan turns, and how fast nozzle and bed get warm |
| `COLDPULL` | ✓ | `COLD_PULL` leads somebody through it |
| `AUTO_RETRACT`, `SWITCHABLE_AUTO_RETRACT` | ✓ | [`EMPTY_NOZZLE`](macros.md#without-a-job) after every print, also one that was given up, and after filament was loaded. It is pushed in again before the first that is to come out, also after a restart, and is known for each tool. What is soft stays. Without that macro it is off. What is back is unloaded without heat |
| `NOZZLE_CLEANER_LITE` | ✓ | `CLEANER_INSTALLED ON=1`, and then it is used before each print, and by `G12` |

### Several tools

| In Prusa's | | Here |
|---|---|---|
| `INDX`, `INDX_HEAD`, `TOOLCHANGER` | ✓ | the head on its bus; `T0` to `T7` and `P0` as Prusa's files have them, tried again if a lock jams, with a person asked in between. A pause waits until the head is out of a dock. Where the docks are: `INDX_DOCK_FIND`, and somebody pushes the head in |
| `TOOL_OFFSET_SENSOR` | ✓ | `G427` at the start of a print, or `MEASURE_NOZZLES`: each nozzle the print needs is cleaned, touches the bed and goes across the coil beside it. That coil is only listened to by somebody who has the firmware that it has: `PRUSA/FIRMWARE.BBF` on the card, of the version that the printer had last |
| `NOZZLE_CLEANER`, `WASTEBIN`, `WASTEBIN_COUNTER` | ✓ | `G12`, `G750`, and a pause once the bin is full (`INDX_BIN_EMPTY`). Where it is: `INDX_BIN_FIND` |
| `MMU2` | ✓ | [the MMU3](boards.md#an-mmu3), with its own firmware from 3.0.4 on: `T0` to `T4`, `Tc`, `M1704` and `M708` as Prusa's files have them, with [`mmu.cfg`](../tools/printers/prusa/mmu.cfg). Before each filament is used, whether it went in is felt by the sensor in the head. If not, it is tried once more, and then somebody is asked. It is not updated from here |
| `FILAMENT_BASE_PRESET_PARAM` | own | the slicer's |

### A print

| In Prusa's | | Here |
|---|---|---|
| `PAUSE` | ✓ | |
| `CANCEL_OBJECT` | ✓ | [something has come off](machine.md#something-has-come-off) |
| `GCODE_COMPATIBILITY`, `HUMAN_INTERACTIONS` | own | a file is only given to the machine that it was sliced for, and [one for Prusa's firmware is printed as it is](#files-as-prusaslicer-makes-them) |
| `SERIAL_PRINT` | own | the app |
| `E2EE_SUPPORT`, `ESP` | own | everything is end-to-end encrypted, and this chip has the Wi-Fi |

### What one sees

| In Prusa's | | Here |
|---|---|---|
| `GUI`, `GUI_W480H320`, `XLCD`, `RESOURCES` | own | [the printer's own screen](screen.md#the-one-that-a-prusa-has), with its knob and with fingers: how it stands, changing the filament, pause, stop, and all that the printer asks. Files and settings are in the app |
| `TRANSLATIONS` | ✓ | [the eight languages](../words/README.md) that Prusa's has, in the app and on its own screen, for all that is about printing. A machine has made them, and until a person has checked one, it says so |
| `LEDS`, `SIDE_LEDS`, `LIGHT_DIMMING` | ✓ | the strip says how the printer is, in Prusa's colours, and the light in the chamber goes down to 40 % while nobody uses it: templates in [`gcode.cfg`](../tools/printers/prusa/gcode.cfg), for anybody to change. It does not blink |

### Files as PrusaSlicer makes them

A file that PrusaSlicer has made for a CORE One prints as it is, with [`gcode.cfg`](../tools/printers/prusa/gcode.cfg)
behind the settings, and `prusa_gcode: True` in `[home_secure]`. What such a file says before the print is done, and not only passed
over:

| | What it does here |
|---|---|
| By `G29 G` | waits until all of the bed is as warm as its sensor says, by Prusa's estimate. It can be skipped in the app |
| By `G29 P9` | the nozzle touches the front of the bed again and again until nothing hangs on it any more. If that does not help, the app asks for a brush |
| By `M555`, `G29 P1` | only where the print will be is measured, and where the nozzle is filled |
| By `M302 S`, `M201 X Y`, `M572`, `M84 E`, `G27` | as Prusa's firmware does it |
| By `M141` | also opens or closes the grille |
| By `M591` | whether it looks for [filament that is stuck](boards.md#filament-on-the-load-cells-chip) |

When a touch counts as a clean one is not Prusa's, which was learnt from many real ones, but made up here. It may ask for the brush too
often, or not often enough.

## Settings

[`tools/printers/prusa/coreone.cfg`](../tools/printers/prusa/coreone.cfg) is a CORE One+ without INDX, and
[`coreonel.cfg`](../tools/printers/prusa/coreonel.cfg) a CORE One L+. With an INDX they are
[`coreone-indx.cfg`](../tools/printers/prusa/coreone-indx.cfg) and [`coreonel-indx.cfg`](../tools/printers/prusa/coreonel-indx.cfg).
Behind them go [`gcode.cfg`](../tools/printers/prusa/gcode.cfg), [`service.cfg`](../tools/printers/prusa/service.cfg) and, with an INDX,
[`indx.cfg`](../tools/printers/prusa/indx.cfg), [`indx-offsets.cfg`](../tools/printers/prusa/indx-offsets.cfg) and
[`indx-find.cfg`](../tools/printers/prusa/indx-find.cfg), or with an MMU3 [`mmu.cfg`](../tools/printers/prusa/mmu.cfg), in this order. Without an INDX [`hotend.cfg`](../tools/printers/prusa/hotend.cfg) is last. With them, and with
Klipper's own code on a simulated board, they home X and Y by their drivers and Z by the nozzle, measure the bed and
print; with an INDX they print files with several nozzles, too, against the Klipper that goes on that board. The app offers them in its list of printers, and asks what is on the printer.

## How it was tried

Each is tried in simulation against the Klipper that goes on the board, and against Prusa's own sources where those say how
something is said. **Nobody has a real one here.** What a table says is there has not moved a real printer until
this page says so.

What needs an INDX is tried with the code of that Klipper itself, at one commit, which every change to PrintSpool is checked with:
`tools/own-board/build.sh 44d8f69fd87a1b4a703597bbd5113666ba4d93fb target/own-board/hyiger https://github.com/hyiger/coreone-indx-klipper`.
