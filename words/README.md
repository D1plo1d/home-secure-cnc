# Other languages

PrintSpool is written in English. All that it says is here in Czech, French, German, Italian, Japanese, Polish, Spanish and Ukrainian,
too: in the app, whatever kind of machine it is about, in the slicers, on the printer's own screens, what the printer asks, and what it
answers to a command.

**A machine has made these translations, and no person has checked them.** Whoever is shown one is told so, in that language, by the
app and by the screen, and is one tap away from English. Why everything is off is there in both. That goes on until people have checked
all of a language.

| | |
|---|---|
| `cs.tsv` … `uk.tsv` | a line for each sentence: in English, a tab, and in that language. `{1}` stands for what is only known when it is said, and `<1>…</1>` for what is written otherwise. In the other language they may be in another order |
| `screen.txt` | those of them that the printers' screens need |

The slicers are pages of their own, which know nothing of other languages: the app puts them into its own, also ones that were
released before there were any (`inTongue` in `web/shop-app/app.js`). What Cura's own settings say is in the slicer itself, mostly in
Cura's own translation: [`web/slicer/words`](../web/slicer/words/README.md).

In English everywhere are

- commands, names of settings, and what is wrong with the code of a macro, which people look up as it is;
- what comes from elsewhere: file names, names that people gave, and what another printer's own firmware says.

`node tools/words/words.mjs --left` lists what else is said and is in no other language. That looks at the source. To see what is on
the page during a test of the app, run that test with `MISSED=<file>`: whatever has no translation is in that file then.

## To check a language

Read its file, change what is not right, and say that you have:

```
npm install --no-save acorn
node tools/words/words.mjs --checked de "Anna Muster"          # all of it
node tools/words/words.mjs --checked de "Anna Muster" 1-200    # only these lines
```

That puts your name behind each line. A line that is changed afterwards counts as not checked. Once all of a language are, nobody is
warned any more.

Look twice at what is about heat, mains power, fire and moving parts, and at what somebody is to press.

## Something new to say

Write it in English, in the app, the screens or a macro. It is in English everywhere then. To have it in the other languages, put it
into all eight files, as `node tools/words/words.mjs --left` has it, and run that with `--write`. A test looks whether the eight say
the same things.

Where a word means two things, say it otherwise in English: `Lamp` for what shines, as `Light` is how strong a print is.

`tools/words/extract.mjs` finds what is said, `home-safe/web/words/words.js` puts it into another language in the app, and
`crates/hs-screen/src/tongue.rs` does on a screen. Both look for whole sentences. What there is no room for on a screen is in English there, and on
the screen of a Prusa a test sees to it that there is nothing of that kind. Its letters for Japanese are only those that it needs: if
there are others, make them with `crates/hs-screen/font/make.py`.
