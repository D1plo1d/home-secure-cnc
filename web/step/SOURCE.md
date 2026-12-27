# Where this is from

STEP is read by [Open CASCADE Technology](https://dev.opencascade.org), the kernel that FreeCAD and
many others read it with, compiled to WebAssembly by
[occt-import-js](https://github.com/kovacsv/occt-import-js) 0.0.23. Both are under the
**LGPL 2.1**, Open CASCADE with an exception of its own: [`LICENSE-LGPL-2.1.txt`](LICENSE-LGPL-2.1.txt), and the package has both. Nothing of
them is in this repository but in packed form, in `web/slicer/releases/1.2/step.slicer`.

    npm pack occt-import-js@0.0.23
    tar xzf occt-import-js-0.0.23.tgz
    web/slicer/pack.py release step package/dist

`pack.py` takes no other file than these:

| File | SHA-256 |
|---|---|
| `occt-import-js.js` | 3fb44ce11d00611f9b3f3c5775d520ebab48930c1f08279b7b1316f05f0d3379 |
| `occt-import-js.wasm` | 33391fc9d94ea5c869a6718488bf0a9a464222bac9bdc764dfe1690cef281952 |

It changes the script in two places. As it is, it makes functions out of text while it runs, which
the frame that it works in does not allow (its `Content-Security-Policy`). The same functions are
closures here (`closures.js`).

To build it from its source, see the README there; the version of Open CASCADE is a submodule.
