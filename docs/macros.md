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
(`#`, `;`, `description`) is left out. The settings have to fit into 9000 bytes with their macros.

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
  `probe`, `display_status`, `exclude_object`, `system_stats`, and fans, pins, lights, heaters and
  sensors by their sections, but for what colours a chain of lights has. Anything else is not there, and
  `'name' in printer` says so.
- **`action_raise_error`** ends the job, and the app shows what it says.
  `action_emergency_stop` turns everything off. `action_respond_info` says nothing: nobody reads
  it.
- **`SAVE_VARIABLE`**, if there is a `[save_variables]`: up to 1000 bytes, which are kept with the
  queue.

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
| `[delayed_gcode]`, `[homing_override]`, `[idle_timeout]`'s `gcode` | there | not there (its `timeout` is) |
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
