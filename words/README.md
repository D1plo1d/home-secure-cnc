# Other languages

PrintSpool is written in English. What it says about printing is here in Czech, French, German, Italian, Japanese, Polish, Spanish and
Ukrainian, too: in the app, on the printer's own screens, and what the printer asks.

**A machine has made these translations, and no person has checked them.** Whoever is shown one is told so, in that language, by the
app and by the screen, and is one tap away from English. Why everything is off is there in both. That goes on until people have checked
all of a language.

| | |
|---|---|
| `cs.tsv` … `uk.tsv` | a line for each sentence: in English, a tab, and in that language. `{1}` stands for what is only known when it is said, and `<1>…</1>` for what is written otherwise. In the other language they may be in another order |
| `screen.txt` | those of them that the printers' screens need |

What is not in them is in English everywhere: what lasers, mills, circuit boards, cameras, belt printers and printers with a
firmware of their own need, setting a printer up by hand, and looking after slicers. `node tools/words/words.mjs --left` lists it.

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

`tools/words/extract.mjs` finds what is said, `web/shop-app/words.js` puts it into another language in the app, and
`crates/hs-screen/src/tongue.rs` does on a screen. Both look for whole sentences. What there is no room for on a screen is in English there, and on
the screen of a Prusa a test sees to it that there is nothing of that kind. Its letters for Japanese are only those that it needs: if
there are others, make them with `crates/hs-screen/font/make.py`.
