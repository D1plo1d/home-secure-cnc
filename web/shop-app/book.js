// SPDX-License-Identifier: AGPL-3.0-or-later
//
// The instructions of an assembly, as a booklet: what there is in the box, and then a step on a
// page. They are drawn from the parts themselves, as line drawings: what is there already is
// white, what is new has its colour and hangs next to where it goes. Whoever builds it can turn
// each drawing round, and have the parts go into place.
//
// Fetched from the device when somebody opens an assembly. It draws; `assembly.js` reads the
// file, and says what is in it.

globalThis.hsBook = (() => {
  "use strict";

  // ------------------------------------------------------------- numbers
  //
  // A place on a thing is turned by nine numbers, row by row, and then moved by three.

  const times = (a, b) => Array.from({ length: 9 }, (_, i) => { const r = 3 * Math.floor(i / 3), c = i % 3; return a[r] * b[c] + a[r + 1] * b[c + 3] + a[r + 2] * b[c + 6]; });
  const put = (m, [x, y, z]) => [m[0] * x + m[1] * y + m[2] * z, m[3] * x + m[4] * y + m[5] * z, m[6] * x + m[7] * y + m[8] * z];
  const plus = (a, b) => a.map((v, k) => v + b[k]);
  const corners = ({ low, high }) => Array.from({ length: 8 }, (_, i) => [0, 1, 2].map((k) => (i >> k & 1 ? high[k] : low[k])));
  /** How the world is turned for somebody who looks from so far round it, and from so far above, in degrees. X goes to the right, and Y up. */
  function lookFrom([around, above]) {
    const a = around * Math.PI / 180, b = above * Math.PI / 180, [s, c, t, d] = [Math.sin(a), Math.cos(a), Math.sin(b), Math.cos(b)];
    return times([1, 0, 0, 0, t, d, 0, -d, t], [c, s, 0, -s, c, 0, 0, 0, 1]);
  }

  // -------------------------------------------------------------- drawing
  //
  // Everything is drawn into one picture that nobody sees, and copied from there: a browser
  // gives a page only so many of these. First come the sides of all things, with a second
  // picture that says of each dot which thing it is and which way that side looks. Wherever one
  // of these changes from a dot to the next there is a line.

  const SIDES = [`#version 300 es
    in vec3 place, normal; uniform mat3 turn, look; uniform vec3 at; uniform vec4 fit; uniform vec2 deep; out vec3 way;
    void main() { vec3 p = look * (turn * place + at); way = look * (turn * normal); gl_Position = vec4((p.xy - fit.xy) * fit.zw, -(p.z - deep.x) * deep.y, 1.); }`,
  `#version 300 es
    precision highp float; in vec3 way; uniform vec3 colour; uniform float id; layout(location = 0) out vec4 seen; layout(location = 1) out vec4 about;
    void main() { vec3 n = normalize(way); if (!gl_FrontFacing) n = -n; float light = .84 + .16 * clamp(dot(n, normalize(vec3(-.35, .75, .6))), 0., 1.); seen = vec4(colour * light, 1.); about = vec4(n.xy * .5 + .5, id, 1.); }`];
  const LINES = [`#version 300 es
    void main() { gl_Position = vec4(gl_VertexID == 1 ? 3. : -1., gl_VertexID == 2 ? 3. : -1., 0., 1.); }`,
  `#version 300 es
    precision highp float; uniform sampler2D seen, about; uniform highp sampler2D depth; uniform float wide, step; uniform vec3 ink; out vec4 colour;
    vec3 way(vec4 a) { vec2 n = a.xy * 2. - 1.; return vec3(n, sqrt(max(0., 1. - dot(n, n)))); }
    float line(ivec2 at, vec4 here, float d, float r) {
      float most = 0.; ivec2 size = textureSize(about, 0) - 1;
      for (int k = 0; k < 4; k++) {
        float turn = float(k) * .7853982; ivec2 by = ivec2(round(vec2(cos(turn), sin(turn)) * r)), p = clamp(at + by, ivec2(0), size), q = clamp(at - by, ivec2(0), size);
        vec4 a = texelFetch(about, p, 0), b = texelFetch(about, q, 0); float da = texelFetch(depth, p, 0).r, db = texelFetch(depth, q, 0).r;
        // Another thing, or nothing behind it: the line is on the nearer side.
        if (abs(a.z - here.z) > .001 && da > d || abs(b.z - here.z) > .001 && db > d) most = 1.;
        if (a.z == here.z && b.z == here.z && here.w > 0.) {
          if (min(dot(way(a), way(here)), dot(way(b), way(here))) < .78) most = max(most, .8);
          if (abs(da + db - 2. * d) > step) most = max(most, .8);
        }
      }
      return most;
    }
    void main() {
      ivec2 at = ivec2(gl_FragCoord.xy); vec4 here = texelFetch(about, at, 0), s = texelFetch(seen, at, 0); float d = texelFetch(depth, at, 0).r;
      float much = here.w > 0. ? line(at, here, d, wide) : 0.;
      colour = vec4(mix(s.rgb, ink, much), 1.) * max(s.a, much);
    }`];
  let stage = null;
  function makeStage() {
    const canvas = document.createElement("canvas"), gl = canvas.getContext("webgl2", { alpha: true, antialias: false, premultipliedAlpha: true, preserveDrawingBuffer: true });
    if (!gl) return null;
    const program = ([vertex, fragment]) => {
      const p = gl.createProgram();
      for (const [kind, text] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) { const s = gl.createShader(kind); gl.shaderSource(s, text); gl.compileShader(s); gl.attachShader(p, s); }
      gl.bindAttribLocation(p, 0, "place"); gl.bindAttribLocation(p, 1, "normal");
      gl.linkProgram(p);
      if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error("The drawings cannot be made in this browser");
      return { p, at: new Proxy({}, { get: (known, name) => (known[name] ??= gl.getUniformLocation(p, name)) }) };
    };
    const own = { canvas, gl, sides: program(SIDES), lines: program(LINES), shapes: new WeakMap(), frame: gl.createFramebuffer(), textures: [0, 1, 2].map(() => gl.createTexture()), size: [0, 0], empty: gl.createVertexArray() };
    canvas.addEventListener("webglcontextlost", (e) => { e.preventDefault(); if (stage === own) stage = null; });
    return own;
  }
  /** A thing as the graphics chip has it. */
  function shapeOf({ gl, shapes }, mesh) {
    let known = shapes.get(mesh);
    if (known) return known;
    const { triangles: t } = mesh, normals = new Float32Array(t.length);
    for (let i = 0; i < t.length; i += 9) {
      const [a, b, c, d, e, f] = [t[i + 3] - t[i], t[i + 4] - t[i + 1], t[i + 5] - t[i + 2], t[i + 6] - t[i], t[i + 7] - t[i + 1], t[i + 8] - t[i + 2]], n = [b * f - c * e, c * d - a * f, a * e - b * d], long = Math.hypot(...n) || 1;
      for (let k = 0; k < 9; k += 1) normals[i + k] = n[k % 3] / long;
    }
    const array = gl.createVertexArray();
    gl.bindVertexArray(array);
    for (const [k, data] of [[0, t], [1, normals]]) { gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer()); gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW); gl.enableVertexAttribArray(k); gl.vertexAttribPointer(k, 3, gl.FLOAT, false, 0, 0); }
    shapes.set(mesh, known = { array, count: t.length / 3 });
    return known;
  }
  const INK = [0.09, 0.09, 0.09];
  /**
   * Draws things onto a canvas. `things`: `[{ mesh, turn, at, colour }]`, with `colour` from 0 to
   * 1. `look`: how the world is turned; `fit`: which place is in the middle, as seen, and how
   * many dots a millimetre has.
   */
  function drawThings(to, things, look, { middle, scale, deep }) {
    stage ||= makeStage();
    if (!stage || !to.width || !to.height) return;
    const { gl, canvas, sides, lines, frame, textures } = stage;
    // Twice as fine as it is shown, for smooth lines, as long as that is not too much.
    const fine = Math.min(2, Math.sqrt(9e6 / (to.width * to.height))), w = Math.round(to.width * fine), h = Math.round(to.height * fine);
    if (stage.size[0] !== w || stage.size[1] !== h) {
      stage.size = [w, h]; canvas.width = w; canvas.height = h;
      gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
      textures.forEach((texture, k) => {
        gl.bindTexture(gl.TEXTURE_2D, texture);
        if (k < 2) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null); else gl.texImage2D(gl.TEXTURE_2D, 0, gl.DEPTH_COMPONENT24, w, h, 0, gl.DEPTH_COMPONENT, gl.UNSIGNED_INT, null);
        for (const what of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, what, gl.NEAREST);
        for (const what of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, what, gl.CLAMP_TO_EDGE);
        gl.framebufferTexture2D(gl.FRAMEBUFFER, k < 2 ? gl.COLOR_ATTACHMENT0 + k : gl.DEPTH_ATTACHMENT, gl.TEXTURE_2D, texture, 0);
      });
    }
    gl.viewport(0, 0, w, h);
    gl.bindFramebuffer(gl.FRAMEBUFFER, frame);
    gl.drawBuffers([gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1]);
    gl.clearColor(0, 0, 0, 0); gl.clearDepth(1); gl.enable(gl.DEPTH_TEST); gl.disable(gl.CULL_FACE); gl.disable(gl.BLEND);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    const { at } = sides;
    gl.useProgram(sides.p);
    gl.uniformMatrix3fv(at.look, true, look);
    gl.uniform4f(at.fit, middle[0], middle[1], 2 * scale * fine / w, 2 * scale * fine / h);
    gl.uniform2f(at.deep, middle[2], 1 / deep);
    things.forEach((thing, k) => {
      const { array, count } = shapeOf(stage, thing.mesh);
      gl.uniformMatrix3fv(at.turn, true, thing.turn); gl.uniform3fv(at.at, thing.at); gl.uniform3fv(at.colour, thing.colour);
      // Neighbours in the list are far apart here, so that two never look like one.
      gl.uniform1f(at.id, (1 + (k * 97) % 254) / 255);
      gl.bindVertexArray(array); gl.drawArrays(gl.TRIANGLES, 0, count);
    });
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.disable(gl.DEPTH_TEST); gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(lines.p); gl.bindVertexArray(stage.empty);
    textures.forEach((texture, k) => { gl.activeTexture(gl.TEXTURE0 + k); gl.bindTexture(gl.TEXTURE_2D, texture); gl.uniform1i(lines.at[["seen", "about", "depth"][k]], k); });
    gl.activeTexture(gl.TEXTURE0);
    const dots = Math.max(1, Math.min(devicePixelRatio || 1, 3) * fine);
    gl.uniform1f(lines.at.wide, Math.max(1, 0.85 * dots)); gl.uniform3fv(lines.at.ink, INK);
    // How much nearer something has to be than what is right behind it to have an edge of its own: about half a millimetre, or what can be seen.
    gl.uniform1f(lines.at.step, Math.max(0.6, 3.2 * dots / (scale * fine)) / (2 * deep));
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    const pen = to.getContext("2d");
    pen.imageSmoothingQuality = "high";
    pen.drawImage(canvas, 0, 0, w, h, 0, 0, to.width, to.height);
  }

  /** `#rrggbb` as light as a drawing takes it: black would have no lines. */
  const tint = (hex, much) => { const n = /^#[0-9a-f]{6}$/i.test(hex || "") ? parseInt(hex.slice(1), 16) : 0xd9dcd6; return [16, 8, 0].map((by) => { const v = (n >> by & 255) / 255; return 1 - much * (1 - Math.max(v, 0.16)); }); };
  const WHITE = [1, 1, 1], FROM = [-32, 26];
  /** Where things have to be for all of them to be seen. */
  function fitTo(places, look, [w, h], edge) {
    const seen = places.map((p) => put(look, p)), low = [0, 1, 2].map((k) => Math.min(...seen.map((p) => p[k]))), high = [0, 1, 2].map((k) => Math.max(...seen.map((p) => p[k])));
    const middle = low.map((v, k) => (v + high[k]) / 2), deep = Math.max(1, Math.hypot(...low.map((v, k) => high[k] - v)));
    return { middle, deep, scale: Math.min((w - 2 * edge) / Math.max(high[0] - low[0], 1), (h - 2 * edge) / Math.max(high[1] - low[1], 1)) };
  }
  const placesOf = ({ mesh, turn, at }) => corners(mesh).map((p) => plus(put(turn, p), at));
  const STILL = [1, 0, 0, 0, 1, 0, 0, 0, 1];
  function sized(canvas) {
    const dots = Math.min(devicePixelRatio || 1, 3), box = canvas.getBoundingClientRect(), w = Math.round(box.width * dots), h = Math.round(box.height * dots);
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; } else canvas.getContext("2d").clearRect(0, 0, w, h);
    return dots;
  }
  /** One part by itself. */
  function drawPart(canvas, mesh, colour) {
    const dots = sized(canvas), look = lookFrom(FROM), thing = { mesh, turn: STILL, at: [0, 0, 0], colour: tint(colour, 0.5) };
    if (canvas.width && canvas.height) drawThings(canvas, [thing], look, fitTo(placesOf(thing), look, [canvas.width, canvas.height], 5 * dots));
  }
  /** Everything put together. `kit`: as `assembly.js` gives it. */
  async function drawWhole(canvas, kit) {
    const all = await thingsOf(kit, kit.steps.length);
    const dots = sized(canvas), look = lookFrom(kit.view || FROM);
    if (!all.length || !canvas.width) return;
    drawThings(canvas, all.map((t) => ({ ...t, colour: tint(t.hue, 0.6) })), look, fitTo(all.flatMap(placesOf), look, [canvas.width, canvas.height], 12 * dots));
  }
  /** What is there after so many steps: each with `step`, the one that it came with. */
  async function thingsOf(kit, steps) {
    const out = [];
    for (const [step, { add }] of kit.steps.slice(0, steps).entries()) for (const one of add) {
      const what = kit.parts[one.part] || kit.hardware[one.hardware], mesh = await kit.mesh(what).catch(() => null);
      if (mesh) out.push({ mesh, what, step, turn: one.turn, at: one.at, from: one.from, hue: what.colour });
    }
    // What does not say from where it comes, comes from above: clear of everything that is there.
    const top = (some) => Math.max(...some.flatMap(placesOf).map((p) => p[2])), base = (some) => Math.min(...some.flatMap(placesOf).map((p) => p[2]));
    for (const thing of out) if (!thing.from) { const before = out.filter((t) => t.step < thing.step); thing.from = before.length ? [0, 0, Math.max(8, 0.35 * (top(before) - base(before)))] : [0, 0, 0]; }
    return out;
  }

  // ------------------------------------------------------------ the booklet

  const STYLE = `
    #book { position: fixed; inset: 0; z-index: 2; background: #fff; color: #161616; display: flex; flex-direction: column; color-scheme: light; font-family: "Helvetica Neue", Helvetica, Arial, system-ui, sans-serif; --line: #cfcfcf; --sunk: #f1f1ef; --muted: #6a6a6a; }
    #book header { display: flex; align-items: center; justify-content: space-between; gap: 1rem; padding: calc(.7rem + env(safe-area-inset-top)) 1rem .4rem; flex: none; }
    #book header p { font-weight: 700; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    #book .leaf { flex: 1; min-height: 0; width: 100%; max-width: 60rem; margin: 0 auto; padding: 0 1rem; display: flex; flex-direction: column; overflow: auto; overscroll-behavior: contain; }
    #book .head { display: flex; align-items: flex-start; gap: 1rem; flex: none; }
    #book .number { font-size: clamp(3.4rem, 16vw, 6rem); line-height: .9; font-weight: 800; letter-spacing: -.05em; min-width: 1.1em; font-variant-numeric: tabular-nums; }
    #book .box { display: flex; flex-wrap: wrap; gap: .2rem .9rem; border: 2px solid #161616; border-radius: .9rem; padding: .5rem .8rem; margin-left: auto; max-width: 75%; }
    #book .thing { display: grid; justify-items: center; text-align: center; font-size: .8rem; line-height: 1.2; }
    #book .thing canvas { width: 4.4rem; height: 3.6rem; } #book .thing b { font-size: 1.25rem; font-weight: 800; }
    #book .thing .none { width: 4.4rem; height: 3.6rem; display: grid; place-items: center; color: var(--muted); font-size: 1.6rem; }
    #book .thing span { max-width: 6.4rem; overflow-wrap: anywhere; } #book .thing em { font-style: normal; color: var(--muted); }
    #book .scene { flex: 1; min-height: 15rem; position: relative; } #book .scene canvas { position: absolute; inset: 0; width: 100%; height: 100%; touch-action: none; cursor: grab; outline-offset: -3px; }
    #book .scene canvas:active { cursor: grabbing; }
    #book .hint { flex: none; text-align: center; color: var(--muted); font-size: .85rem; padding-top: .3rem; }
    #book .say { flex: none; padding: .5rem 0; font-size: 1.05rem; max-width: 40rem; margin: 0 auto; width: 100%; }
    #book .mind { display: flex; gap: .7rem; align-items: center; border: 2px solid #161616; border-radius: .9rem; padding: .55rem .8rem; margin-top: .5rem; font-weight: 600; }
    #book .mind svg { width: 2.2rem; flex: none; }
    #book .cover { font-size: clamp(2.6rem, 13vw, 5.5rem); font-weight: 800; letter-spacing: -.045em; line-height: .95; overflow-wrap: anywhere; margin: 1rem 0 .3rem; }
    #book h4 { font-size: 1.3rem; margin: 1.2rem 0 .5rem; letter-spacing: -.02em; } #book .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(6.6rem, 1fr)); gap: 1rem .6rem; }
    #book footer { flex: none; display: flex; align-items: center; gap: .8rem; padding: .6rem 1rem calc(.8rem + env(safe-area-inset-bottom)); max-width: 60rem; width: 100%; margin: 0 auto; }
    #book footer .way { flex: 1; height: .3rem; border-radius: 1rem; background: var(--sunk); overflow: hidden; } #book footer .way i { display: block; height: 100%; background: #161616; }
    #book .side { background: var(--sunk); color: #161616; } #book .main { background: #161616; color: #fff; min-width: 7rem; }
    #book button:focus-visible, #book canvas:focus-visible { outline: 3px solid #161616; }
    @media (min-width: 700px) { #book .leaf { padding: 0 2rem; } #book .thing canvas, #book .thing .none { width: 6rem; height: 5rem; } }`;
  const MIND = `<svg viewBox="0 0 40 36" aria-hidden="true"><path d="M20 3 37.5 33.5h-35z" fill="none" stroke="#161616" stroke-width="3" stroke-linejoin="round"/><path d="M20 13v10" stroke="#161616" stroke-width="3.4" stroke-linecap="round"/><circle cx="20" cy="28.4" r="2" fill="#161616"/></svg>`;

  let opened = null; // Takes away the one that is open.
  /**
   * Opens the booklet. `kit`: as `assembly.js` gives it. `stands(id)`: what there is to say of a
   * part of it that is being made here, `{ made, of, words }`, if it is; `title`: which one it is
   * for, if there are several.
   */
  function open(kit, { stands = () => null, title = "", at = 0 } = {}) {
    opened?.();
    const root = document.createElement("div"), pages = ["cover", "box", ...kit.steps.keys()];
    root.id = "book"; root.setAttribute("role", "dialog"); root.setAttribute("aria-modal", "true"); root.setAttribute("aria-label", `Instructions for ${kit.name}`);
    root.innerHTML = `<style>${STYLE}</style><header><p>${esc(kit.name)}${title ? ` <span class="muted">${esc(title)}</span>` : ""}</p><button class="side" data-book="leave">Close</button></header><div class="leaf"></div>
      <footer><button class="side" data-book="back">Back</button><div class="way"><i></i></div><button class="main" data-book="next">Next</button></footer>`;
    document.body.append(root);
    const leaf = root.querySelector(".leaf"), $ = (what) => root.querySelector(what);
    let page = Math.min(at, pages.length - 1), run = 0, redraw = () => {}, touched = false;

    /** Some of a part, or of something out of the box. */
    const thing = (what, count, more = "") => `<div class="thing">${what.file ? `<canvas data-mesh="${esc(what.id)}" data-sort="${what.sort}" aria-hidden="true"></canvas>` : `<div class="none" aria-hidden="true">●</div>`}<b>${count}×</b><span>${esc(what.name)}${more ? `<br><em>${esc(more)}</em>` : ""}</span></div>`;
    async function drawParts() {
      const mine = run;
      for (const canvas of leaf.querySelectorAll("canvas[data-mesh]")) {
        const what = (canvas.dataset.sort === "part" ? kit.parts : kit.hardware)[canvas.dataset.mesh], mesh = await kit.mesh(what).catch(() => null);
        if (mine !== run) return;
        if (mesh) drawPart(canvas, mesh, what.colour);
      }
    }
    const count = (add) => { const all = new Map(); for (const { part, hardware } of add) { const what = kit.parts[part] || kit.hardware[hardware]; all.set(what, (all.get(what) || 0) + 1); } return [...all]; };

    function show() {
      const mine = ++run, what = pages[page];
      redraw = () => {};
      $(".way i").style.width = `${100 * (page + 1) / pages.length}%`;
      $('[data-book="back"]').disabled = !page;
      $('[data-book="next"]').textContent = page === pages.length - 1 ? "Done" : "Next";
      leaf.scrollTop = 0;
      if (what === "cover") {
        leaf.innerHTML = `<p class="cover">${esc(kit.name)}</p>${kit.about ? `<p class="muted">${esc(kit.about)}</p>` : ""}<div class="scene"><canvas></canvas></div>${[kit.by && `By ${kit.by}`, kit.licence].filter(Boolean).length ? `<p class="small muted" style="padding:.4rem 0">${esc([kit.by && `By ${kit.by}`, kit.licence].filter(Boolean).join(" · "))}</p>` : ""}`;
        scene($(".scene canvas"), kit.steps.length, mine, true);
      } else if (what === "box") {
        const parts = Object.values(kit.parts), hardware = Object.values(kit.hardware), missing = parts.filter((p) => { const s = stands(p.id); return s && s.made < s.of; });
        leaf.innerHTML = `${kit.tools.length ? `<h4>You need</h4><p>${kit.tools.map(esc).join(" · ")}</p>` : ""}${hardware.length ? `<h4>From the shop</h4><div class="grid">${hardware.map((p) => thing(p, p.count)).join("")}</div>` : ""}
          <h4>Made here</h4>${missing.length ? `<p class="muted small" style="margin-bottom:.6rem">Not all of it is made yet.</p>` : ""}<div class="grid">${parts.map((p) => thing(p, p.count, stands(p.id)?.words || p.madeOf)).join("")}</div>`;
        drawParts();
      } else {
        const { add, say, mind } = kit.steps[what], lacks = count(add).filter(([p]) => p.sort === "part").map(([p]) => [p, stands(p.id)]).filter(([, s]) => s && s.made < s.of);
        leaf.innerHTML = `<div class="head"><div class="number">${what + 1}</div>${add.length ? `<div class="box">${count(add).map(([p, n]) => thing(p, n)).join("")}</div>` : ""}</div>
          <div class="scene"><canvas tabindex="0" role="img" aria-label="${esc(`Step ${what + 1}: ${say || count(add).map(([p, n]) => `${n} × ${p.name}`).join(", ")}`)}"></canvas></div>${touched ? "" : `<p class="hint">Tap it to put it together. Drag to turn it.</p>`}
          <div class="say">${say ? `<p>${esc(say)}</p>` : ""}${mind ? `<div class="mind">${MIND}<p>${esc(mind)}</p></div>` : ""}${lacks.map(([p, s]) => `<p class="small muted">${esc(p.name)}: ${esc(s.words)}</p>`).join("")}</div>`;
        drawParts();
        scene($(".scene canvas"), what + 1, mine, false);
      }
    }

    /** A drawing that can be turned, and whose new parts go into place at a tap. */
    async function scene(canvas, steps, mine, whole) {
      const all = await thingsOf(kit, steps);
      if (mine !== run || !all.length) return;
      if (stage === null && !(stage = makeStage())) { canvas.parentElement.innerHTML = `<p class="muted" style="padding:2rem 0;text-align:center">This browser cannot draw it.</p>`; return; }
      const view = [...(kit.steps[steps - 1]?.view || kit.view || FROM)], last = steps - 1, isNew = (t) => !whole && t.step === last;
      let there = 0, goal = 0, since = 0, waiting = false, held = null, moved = 0, zoom = 1;
      const fit = () => { const look = lookFrom(view); return fitTo(all.flatMap((t) => [...placesOf(t), ...(isNew(t) ? placesOf({ ...t, at: plus(t.at, t.from) }) : [])]), look, [canvas.width, canvas.height], 14 * Math.min(devicePixelRatio || 1, 3)); };
      let fitted = null, was = "";
      const draw = () => {
        if (mine !== run || !canvas.isConnected) return;
        const dots = sized(canvas), look = lookFrom(view), size = `${canvas.width} ${canvas.height}`;
        if (!canvas.width || !canvas.height) return;
        // As large as it was at first, whichever way it is turned from then on.
        if (size !== was) { const now = fit(), centre = [0, 1, 2].map((k) => now.middle[0] * look[k] + now.middle[1] * look[3 + k] + now.middle[2] * look[6 + k]); fitted = { ...now, centre }; was = size; }
        const by = 1 - (there < .5 ? 2 * there * there : 1 - 2 * (1 - there) ** 2), scale = fitted.scale * zoom, middle = put(look, fitted.centre), place = (t) => (isNew(t) ? plus(t.at, t.from.map((v) => v * by)) : t.at);
        drawThings(canvas, all.map((t) => ({ ...t, at: place(t), colour: whole ? tint(t.hue, 0.6) : isNew(t) ? tint(t.hue, 0.62) : WHITE })), look, { middle, deep: 1.6 * fitted.deep, scale });
        // Where each of the new ones goes.
        const pen = canvas.getContext("2d"), on = (p) => { const [x, y] = put(look, p); return [canvas.width / 2 + (x - middle[0]) * scale, canvas.height / 2 - (y - middle[1]) * scale]; };
        pen.strokeStyle = pen.fillStyle = "#161616"; pen.lineWidth = 1.5 * dots; pen.lineCap = "round";
        for (const t of all) if (isNew(t) && by > 0.12 && Math.hypot(...t.from) > 0.5) {
          const box = placesOf(t), half = [0, 1, 2].map((k) => (Math.min(...box.map((p) => p[k])) + Math.max(...box.map((p) => p[k]))) / 2);
          // From the end of it that goes first, to where that end comes to lie.
          const long = Math.hypot(...t.from), way = t.from.map((v) => v / long), reach = Math.min(...box.map((p) => p.reduce((s, v, k) => s + (v - half[k]) * way[k], 0)));
          const tip = plus(half, way.map((v) => v * reach)), [x0, y0] = on(plus(tip, t.from.map((v) => v * by))), [x1, y1] = on(tip), far = Math.hypot(x1 - x0, y1 - y0);
          if (far < 9 * dots) continue;
          const [dx, dy] = [(x1 - x0) / far, (y1 - y0) / far], head = 6.5 * dots;
          pen.setLineDash([5 * dots, 4.5 * dots]); pen.beginPath(); pen.moveTo(x0, y0); pen.lineTo(x1 - dx * head, y1 - dy * head); pen.stroke(); pen.setLineDash([]);
          pen.beginPath(); pen.moveTo(x1, y1); pen.lineTo(x1 - dx * head * 1.5 - dy * head * .62, y1 - dy * head * 1.5 + dx * head * .62); pen.lineTo(x1 - dx * head * 1.5 + dy * head * .62, y1 - dy * head * 1.5 - dx * head * .62); pen.closePath(); pen.fill();
        }
      };
      const later = () => { if (waiting) return; waiting = true; requestAnimationFrame((now) => { waiting = false; if (there !== goal) { const passed = Math.min(50, now - (since || now)); since = now; there = goal > there ? Math.min(goal, there + passed / 700) : Math.max(goal, there - passed / 700); if (there !== goal) later(); } draw(); }); };
      const together = () => { goal = goal ? 0 : 1; since = 0; if (matchMedia("(prefers-reduced-motion: reduce)").matches) there = goal; canvas.dataset.together = String(!!goal); touch(); later(); };
      const touch = () => { if (!touched) { touched = true; $(".hint")?.style.setProperty("visibility", "hidden"); } };
      const turn = (dx, dy) => { view[0] += dx; view[1] = Math.max(-89, Math.min(89, view[1] + dy)); touch(); later(); };
      canvas.addEventListener("pointerdown", (e) => { canvas.setPointerCapture(e.pointerId); held = [e.clientX, e.clientY]; moved = 0; });
      canvas.addEventListener("pointermove", (e) => { if (!held) return; const [dx, dy] = [e.clientX - held[0], e.clientY - held[1]]; moved += Math.abs(dx) + Math.abs(dy); if (moved > 6) turn(-dx * .5, dy * .5); held = [e.clientX, e.clientY]; });
      for (const over of ["pointerup", "pointercancel"]) canvas.addEventListener(over, (e) => { if (held && moved <= 6 && over === "pointerup" && !whole) together(); held = null; e.stopPropagation(); });
      canvas.addEventListener("wheel", (e) => { e.preventDefault(); zoom = Math.max(.5, Math.min(6, zoom * Math.exp(-e.deltaY / 500))); later(); }, { passive: false });
      canvas.addEventListener("keydown", (e) => { const by = { ArrowUp: [0, 10], ArrowDown: [0, -10] }[e.key]; if (by) { e.preventDefault(); e.stopPropagation(); turn(...by); } else if (e.key === " " || e.key === "Enter") { e.preventDefault(); e.stopPropagation(); if (!whole) together(); } });
      redraw = later;
      draw();
      canvas.dataset.drawn = "true";
    }

    const go = (by) => { if (page + by >= pages.length) return leave(); page = Math.max(0, page + by); show(); };
    const keys = (e) => { if (e.key === "ArrowRight") go(1); else if (e.key === "ArrowLeft") go(-1); else if (e.key === "Escape") { e.stopPropagation(); leave(); } };
    const again = () => { redraw(); drawParts(); };
    function leave() { run += 1; root.remove(); removeEventListener("resize", again); document.removeEventListener("keydown", keys, true); if (opened === leave) opened = null; }
    root.addEventListener("click", (e) => { const what = e.target.closest("[data-book]")?.dataset.book; if (what === "leave") leave(); else if (what) go(what === "next" ? 1 : -1); });
    addEventListener("resize", again);
    document.addEventListener("keydown", keys, true);
    opened = leave;
    show();
    $('[data-book="next"]').focus({ preventScroll: true });
    return leave;
  }

  return { open, drawWhole, drawPart, lookFrom, thingsOf, times, put };
})();
