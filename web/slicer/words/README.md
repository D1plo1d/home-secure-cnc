# What Cura's settings say, in other languages

The names, explanations and choices of Cura's settings, for the settings sheet in the slicer. A line is

```
whose  TAB  in English  TAB  in that language  TAB  Cura
```

`whose` is `layer_height label`, `layer_height description` or `infill_pattern option grid`. `Cura` at the end: it is from
UltiMaker's own translation of Cura 5.14.0 (<https://github.com/Ultimaker/Cura>, `resources/i18n`), unchanged, and under Cura's
licence, the [LGPL 3](../cura/LICENSE-LGPL-3.0). **Nothing at the end: a machine has translated it, and no person has checked it.**
That is what Cura has not: all of Ukrainian, a third of Polish, a fifth of Czech, and what the port added for belt printers.

These files are packed into `cura.slicer` by `web/slicer/pack.py release cura`, as they belong to that version of Cura: a slicer that
is updated brings its own. They come last in it, so that nobody waits for them. `web/slicer/words/take.py` brings them in step with
another version of Cura.
