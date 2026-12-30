# Macros

People who ran Klipper have macros in their `printer.cfg`, and the G-code from their slicer
begins with one: `START_PRINT BED=60 HOTEND=210`. They work here as they are:

```ini
[gcode_macro START_PRINT]
variable_cleaned: False
gcode:
    {% set BED = params.BED|default(60)|float %}
    M140 S{BED}
    G28
    {% if printer.extruder.temperature < 150 %}
        M109 S150
    {% endif %}
    ...
```

Paste the whole `printer.cfg` when setting the printer up, and behind it the files that it
includes. A macro that makes no sense is refused then, with its line. What is only for people
(`#`, `;`, `description`) is left out. The settings have to fit into 100,000 bytes with their macros.

## What there is

- **The language**: Jinja's, with `{` and `}` around what is written into the lines.
  `{% if %}`, `{% for %}` with `loop`, `{% set %}` also as a block, `{% macro %}`, `{% with %}`,
  `{% filter %}`, `{% raw %}`; `namespace`, `range`, `dict`, `cycler`, `joiner`; Jinja's filters
  and tests, and Python's methods for texts, lists and dictionaries; numbers are written as Python
  writes them. Not there: `include` and the like, loops with `recursive`, `{% call %}`, `random`,
  `groupby`, `urlize`, `wordwrap`, `xmlattr`, `pprint`, `striptags`, `urlencode` and
  `filesizeformat`.
- **`params`** and **`rawparams`**, in both of Klipper's ways to read them.
- **`variable_name`** and `SET_GCODE_VARIABLE`; `rename_existing`; macros that call others; one that
  calls itself is refused.
- **`printer`**: `toolhead`, `gcode_move`, `extruder`, `heater_bed`, `heaters`, `fan`,
  `configfile` (`config` and `settings`, of what is kept of `printer.cfg`), `gcode_macro NAME`,
  `gcode.commands`, `bed_mesh`, `firmware_retraction`, `filament_switch_sensor filament`,
  `save_variables`, `print_stats`, `virtual_sdcard`, `pause_resume`, `idle_timeout`, `webhooks`,
  `probe`, `manual_probe`, `bed_screws`, `query_endstops`, `z_thermal_adjust`, `display_status`, `exclude_object`, `system_stats`, and fans, pins, lights, heaters and
  sensors by their sections, but for what colours a chain of lights has. Anything else is not there, and
  `'name' in printer` says so.
- **`action_raise_error`** ends the job, and the app shows what it says.
  `action_emergency_stop` turns everything off.
- **Messages**: `action_respond_info`, `RESPOND` and `M118` come up in the app under Macros, the last
  eight of them, once what comes before them is done: homing, heating and the like. `M117` and `SET_DISPLAY_TEXT` are shown with the print.
- **What is on the bed**: `printer.exclude_object.objects`, with their middles and outlines, as the job
  has said with `EXCLUDE_OBJECT_DEFINE`.
- **`SAVE_VARIABLE`**, if there is a `[save_variables]`: up to 1000 bytes, which are kept with the
  queue.

## Without a job

In the app a person can run a macro, with what it takes, or type a line of G-code. While nothing is
made that is done at once, and what gets hot or is switched on stays so. During a print it comes in
between two of its lines. In a pause it is done beside the print: the head may move and filament may
go in, and the print goes on from where it was, with its own speeds and zeros. Homing is refused then.
What goes wrong with it is said, and is no reason to give a print up. Only printers do this, not
lasers or mills by themselves.

The same way these are run, when it is time:

- **`[delayed_gcode name]`**, with `initial_duration` and `UPDATE_DELAYED_GCODE`;
- **`[idle_timeout]`'s `gcode`**, once nobody has used the machine for that long. The heaters go off
  in any case;
- **`runout_gcode`** and **`insert_gcode`** of a filament sensor;
- **`press_gcode`** and **`release_gcode`** of a `[gcode_button]`.

**`[homing_override]`** is what `G28` comes to, with `axes` and `set_position_x`, `_y` and `_z`, also
when somebody presses Home. In it `G28` is the machine's own, and Z homes where the head is.

**`TAKE_NOZZLE`**, if there is a macro of that name, is run before a print goes on after a crash, a power cut or a nozzle that
has come off: X and Y are at home, and the head is over the print. It is to see to it that the right nozzle is in the head.
If it fails, a person is asked, and it is run again. [`indx.cfg`](../tools/printers/prusa/indx.cfg) has one.

**`EMPTY_NOZZLE`**, if there is a macro of that name, is run after every print, also one that a person has given up, and after
filament was loaded: `S` is how hot the nozzle has to be then. It is to pull the filament out of the nozzle, so that nothing
drips while the next print begins, and to say so: `FILAMENT_PULLED LENGTH=` in millimetres. That is remembered in
`save_variables`, over a restart too. The filament is pushed in again before the next that is to come out, and until then a print
cannot pull it back further. `FILAMENT_PULLED TOOL=` says which of eight tools is in the head, or none with -1.
`printer.home_secure.pulled` is how far it is back, or none if nobody knows, `.hot` how hot the nozzle was to be when something
came out last, and `.materials` and `.heats` what is loaded in each place. [`gcode.cfg`](../tools/printers/prusa/gcode.cfg) has one.

**For macros that move filament**: `COLD_FILAMENT` lets the extruder move with a cold nozzle until `COLD_FILAMENT ENABLE=0` or the end
of the job, which is only for filament that does not reach what melts it. `LIMIT_AXES` with `XY_SPEED=`, `XY_ACCEL=`, `Z_SPEED=` and
`Z_ACCEL=` says how fast each may be at most.

**Questions**: `RESPOND TYPE=command MSG="action:prompt_begin ..."` with `prompt_text`, `prompt_button`, `prompt_footer_button`,
`prompt_show` and `prompt_end`, as in Klipper. The app shows them, and a button says its G-code.

**`CRASH_DETECTION`** is for a machine whose drivers feel that the head is held up. `ENABLE=0`: not now. `RECOVER=0`: then
everything stops, as nobody could go on from there. `PAUSE=0`: the head is among things that it could not leave straight,
so a pause and giving up wait until `PAUSE=1`.

**Lights and pins by a template**: `[display_template]` with `param_`, `render()`, `SET_LED_TEMPLATE` and
`SET_PIN TEMPLATE=`. They are worked out twice a second, whatever the machine does.

**`SAVE_CONFIG`** writes into the settings what was found out: `PID_CALIBRATE`, `SHAPER_CALIBRATE`, `BED_TILT_CALIBRATE`,
`Z_OFFSET_APPLY_PROBE`, `Z_OFFSET_APPLY_ENDSTOP`, `SKEW_PROFILE SAVE=`, and all that is found [with a sheet of paper](machine.md#with-a-sheet-of-paper). In a print it waits until that is
over: Klipper ends the print for it. As with Klipper the machine has to home again.

**`CHOOSE_HOTEND NAME=high`** has the settings go by another one of `[hotends]`, which has a line for each, `high: PT1000, 415`: what its
sensor is called and how hot it may be. It waits until nothing is made. If a printer that was just switched on has a sensor that makes no
sense, but would to another one of these, the settings go by that one by themselves.

`BED_MESH_CALIBRATE` may say which part of the bed (`MESH_MIN`, `MESH_MAX`, `PROBE_COUNT`, and for round
beds `MESH_RADIUS`, `MESH_ORIGIN`, `ROUND_PROBE_COUNT`), or find that out: with `ADAPTIVE=1` it is where
the job says that it has something. A mesh of a part of the bed is for that job alone. If no job
measures the bed, the printer does so by itself, once, before the first one lays anything down.

## A pause of one's own

`PAUSE`, `RESUME` and `CANCEL_PRINT` can be macros, with the ones that there are under another
name (`rename_existing`), and `M600` too. As with Klipper, the lines behind `BASE_PAUSE` are obeyed
first, and then the job waits. If they took the head somewhere, it waits there, with the filament
as they left it; if not, it gets out of the way as in any pause. When a person has it go on, `RESUME`
is worked out if it is a macro, and the head is back where it was before the pause.

These macros count when the job says `PAUSE`. A pause from the app, or for want of filament, is the
printer's own ([`machine.md`](machine.md)).

## What is different on purpose

| | Klipper | here |
|---|---|---|
| What a job changes: variables, limits, offsets | lasts until a restart | is for that job |
| What is typed while nothing is made | speeds, zeros and `G91` stay | each begins as a job does |
| `[idle_timeout]`'s `gcode` | in place of switching off | besides |
| `SAVE_CONFIG` in a print | ends it | waits until it is over |
| Homing and probing in a pause | possible, and loses the print | refused |
| Numbers | whole ones of any size | up to 18 digits, or it is wrong |
| How long one may take | any | so many steps that a loop without an end is found, and 64 kB of lines |
| `printer.configfile.settings` | with what Klipper takes where nothing is said | only what is said |

## How it is done

The core with the motors knows only the names (`hs_cnc::Names`). When it reads a line that begins
with one, it stops reading and asks (`hs_cnc::Ask`), with how the printer stands. The other core
works the macro out (`crates/hs-macro`) and answers with lines up to the next macro that is called,
so that this one sees the printer as it is by then. The moves that are queued go on meanwhile. An
answer takes up to 20 ms.

After a power cut the job is read again up to where it was, and its macros are worked out again.
That is one more reason why what they remember is for one job.

## Beside Klipper

- `tools/klipper/templates.py` makes templates up and compares what comes out with Jinja. Of
  60,000 all but ten came to the same or were wrong for both. The ten use `not` as if it were a
  name, or read a name in a loop that is set behind it, where Jinja forgets the name.
- `tools/klipper/compare.py` has Klipper and the firmware run the same jobs with the same macros:
  purge lines, spirals, macros in macros, a `G4` and an `M900` of one's own. In 200 jobs, with 89
  million steps, every motor was where Klipper has it.

All of that is simulation.
