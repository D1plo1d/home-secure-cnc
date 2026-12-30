// SPDX-License-Identifier: AGPL-3.0-or-later
//
// What the settings that a 3MF file brings along are in Cura's words: `given3mf` for `prepare.js`. PrusaSlicer's and Bambu
// Studio's or OrcaSlicer's are translated one by one; Cura's own have their names already. Nothing here says which of them
// are used, only what each is about: the part, or the printer and the filament that the file was made for.
//
// A row is `{ group: "part" | "machine", name, sets: { Cura's setting: value }, say, filament, plastic, part }`. `say`: which
// of its values are shown; `filament`: the number in the file of the one it is for; `plastic`: it goes by the kind of
// filament; `part`: the name of the part, if it is only for one. Cura's have no `group`: that goes by Cura's own categories.

const PATTERNS = {
  rectilinear: "zigzag", "zig-zag": "zigzag", zigzag: "zigzag", monotonic: "zigzag", monotonicline: "lines", monotoniclines: "lines", alignedrectilinear: "lines", line: "lines",
  grid: "grid", triangles: "triangles", stars: "trihexagon", "tri-hexagon": "trihexagon", cubic: "cubic", adaptivecubic: "cubicsubdiv", supportcubic: "cubicsubdiv", quartercubic: "quarter_cubic",
  concentric: "concentric", honeycomb: "honeycomb", gyroid: "gyroid", lightning: "lightning",
};
const SEAMS = { aligned: { z_seam_type: "sharpest_corner" }, nearest: { z_seam_type: "shortest" }, random: { z_seam_type: "random" }, rear: { z_seam_type: "back", z_seam_position: "back" } };
Object.assign(SEAMS, { back: SEAMS.rear, aligned_back: SEAMS.rear });
/** Which of a Bambu Lab's plates has its temperature where. */
const PLATES = { "Cool Plate": "cool_plate_temp", "Engineering Plate": "eng_plate_temp", "High Temp Plate": "hot_plate_temp", "Textured PEI Plate": "textured_plate_temp", "Supertack Plate": "supertack_plate_temp" };
/** Words of a setting's name, for one that nobody has given another. */
const inWords = (key) => { const text = key.replace(/_/g, " "); return text[0].toUpperCase() + text.slice(1); };

/**
 * PrusaSlicer's, Bambu Studio's and OrcaSlicer's. `said`: what the file says, by its own names, `base`: what that goes by
 * where it says nothing, `count`: how many filaments there are. Gives `{ rows, none, known }`: `none` is what has no match, as
 * `{ name, why }`, and `known` which of its settings were looked at.
 */
function translated(isPrusa, said, base, count) {
  const rows = [], none = [], known = new Set();
  /** What it says of a setting, whose names are given as `prusa|bambu`. One that both call the same has one. */
  const nameOf = (names) => { const [p, b = p] = names.split("|"); return isPrusa ? p : b; };
  const raw = (names, k = 0) => {
    const name = nameOf(names);
    known.add(name);
    let v = said[name] ?? base[name];
    if (typeof v === "string" && isPrusa && LISTS.has(name)) v = v.split(",");
    // One for each filament, or several for each: one for every kind of nozzle.
    if (Array.isArray(v)) v = v[v.length >= count && count ? k * Math.floor(v.length / count) : 0] ?? v[0];
    return v === undefined || v === null || v === "" || v === "nil" ? undefined : String(v);
  };
  /** The same as a number. A share is one of `whole`. */
  const num = (names, whole, k) => { const v = raw(names, k), n = parseFloat(v); return !Number.isFinite(n) ? undefined : String(v).endsWith("%") && whole !== undefined ? n * whole / 100 : n; };
  const yes = (names) => { const v = raw(names); return v === undefined ? undefined : v === "1" || v === "true"; };
  const isSaid = (list) => list.some((names) => said[nameOf(names)] !== undefined);
  const tidy = (n) => Math.round(n * 10000) / 10000;
  const row = (group, name, list, sets, more = {}) => {
    list.forEach((names) => known.add(nameOf(names)));
    if (!isSaid(list) || !sets || Object.values(sets).some((v) => v === undefined || Number.isNaN(v))) return;
    rows.push({ group, name, sets: Object.fromEntries(Object.entries(sets).map(([k, v]) => [k, typeof v === "number" ? tidy(v) : v])), ...more });
  };
  const lacks = (name, why, is) => { if (is) none.push({ name, why }); };
  const NOT = "Cura has nothing like it";

  // ---- about the part
  const layer = num("layer_height"), isVase = yes("spiral_vase|spiral_mode"), at = (n) => (n === undefined ? undefined : Math.max(0, Math.round(n)));
  row("part", "Layers", ["layer_height"], { layer_height: layer });
  row("part", "First layer", ["first_layer_height|initial_layer_print_height"], { layer_height_0: num("first_layer_height|initial_layer_print_height", layer) });
  row("part", "Vase: one wall that winds up", ["spiral_vase|spiral_mode"], isVase ? { magic_spiralize: true } : null);
  /** So many layers, or as many as it takes to be so thick. */
  const shell = (layers, thick) => { const n = num(layers), t = num(thick) ?? 0; return n === undefined ? undefined : n === 0 ? 0 : Math.max(n, layer > 0 ? Math.ceil(t / layer - 1e-6) : 0); };
  if (!isVase) {
    row("part", "Walls", ["perimeters|wall_loops"], { wall_line_count: at(num("perimeters|wall_loops")) });
    row("part", "Layers on top", ["top_solid_layers|top_shell_layers", "top_solid_min_thickness|top_shell_thickness"], { top_layers: at(shell("top_solid_layers|top_shell_layers", "top_solid_min_thickness|top_shell_thickness")) });
    row("part", "Infill", ["fill_density|sparse_infill_density"], { infill_sparse_density: num("fill_density|sparse_infill_density") });
    const pattern = raw("fill_pattern|sparse_infill_pattern"), like = PATTERNS[pattern];
    row("part", "Infill pattern", ["fill_pattern|sparse_infill_pattern"], like ? { infill_pattern: like } : null);
    lacks(`Infill pattern: ${pattern}`, NOT, pattern && !like && num("fill_density|sparse_infill_density") > 0 && isSaid(["fill_pattern|sparse_infill_pattern"]));
    const angle = num("fill_angle|infill_direction");
    row("part", "Infill direction", ["fill_angle|infill_direction"], angle !== undefined && ((angle % 90) + 90) % 90 !== 45 ? { infill_angles: `[${tidy(angle)}, ${tidy(angle + 90)}]` } : null);
    lacks("Infill in every few layers only", NOT, num("infill_every_layers") > 1 || yes("infill_combination"));
  }
  row("part", "Layers at the bottom", ["bottom_solid_layers|bottom_shell_layers", "bottom_solid_min_thickness|bottom_shell_thickness"], { bottom_layers: at(shell("bottom_solid_layers|bottom_shell_layers", "bottom_solid_min_thickness|bottom_shell_thickness")) });

  const kind = isPrusa ? "" : raw("support_type") ?? "", style = raw("support_material_style|support_style") ?? "";
  // Only where somebody has painted them, which is not read.
  const byHand = isPrusa ? yes("support_material_auto") === false : kind.includes("manual"), isOn = yes("support_material|enable_support");
  row("part", "Supports", ["support_material|enable_support"], { support_enable: isOn && !byHand });
  if (isOn) {
    row("part", "Support shape", ["support_material_style|support_style", "support_type"], { support_structure: /tree|organic/.test(isPrusa ? style : `${kind} ${kind ? "" : style}`) ? "tree" : "normal" });
    const only = yes("support_material_buildplate_only|support_on_build_plate_only");
    row("part", "Where supports stand", ["support_material_buildplate_only|support_on_build_plate_only"], only === undefined ? null : { support_type: only ? "buildplate" : "everywhere" });
    const steep = num("support_material_threshold|support_threshold_angle");
    // They measure from the bed and Cura from upright. 0 is as the slicer sees fit.
    row("part", "Supports from", ["support_material_threshold|support_threshold_angle"], steep > 0 ? { support_angle: Math.min(90, Math.max(0, 90 - steep)) } : null);
    row("part", "Gap above supports", ["support_material_contact_distance|support_top_z_distance"], { support_top_distance: num("support_material_contact_distance|support_top_z_distance") });
    const lid = num("support_material_interface_layers|support_interface_top_layers");
    row("part", "Roof on supports", ["support_material_interface_layers|support_interface_top_layers"], lid === undefined ? null : lid > 0 && layer ? { support_roof_enable: true, support_roof_height: lid * layer } : { support_roof_enable: false }, { say: ["support_roof_enable"] });
  }

  const brim = raw("brim_type"), wide = num("brim_width"), raft = num("raft_layers");
  if (raft > 0) row("part", "Holding on to the bed", ["raft_layers"], { adhesion_type: "raft" });
  else if (wide > 0 && !["no_brim", "auto_brim", "inner_only"].includes(brim)) row("part", "Holding on to the bed", ["brim_width", "brim_type"], { adhesion_type: "brim", brim_width: wide, brim_gap: num("brim_separation|brim_object_gap") ?? 0 }, { say: ["adhesion_type", "brim_width"] });
  known.add(nameOf("brim_separation|brim_object_gap"));

  row("part", "Seam", ["seam_position"], SEAMS[raw("seam_position")]);
  const iron = raw("ironing_type");
  row("part", "Ironing", ["ironing|ironing_type", "ironing_type"], (isPrusa ? yes("ironing") : iron && iron !== "no ironing") && iron !== "solid" ? { ironing_enabled: true, ironing_only_highest_layer: iron === "topmost" } : null, { say: ["ironing_enabled"] });
  const fuzzy = raw("fuzzy_skin");
  row("part", "Fuzzy skin", ["fuzzy_skin", "fuzzy_skin_thickness", "fuzzy_skin_point_dist|fuzzy_skin_point_distance"], fuzzy && !["none", "disabled_fuzzy"].includes(fuzzy) ? { magic_fuzzy_skin_enabled: true, magic_fuzzy_skin_outside_only: fuzzy === "external", magic_fuzzy_skin_thickness: num("fuzzy_skin_thickness") ?? 0.3, magic_fuzzy_skin_point_dist: num("fuzzy_skin_point_dist|fuzzy_skin_point_distance") ?? 0.8 } : null, { say: ["magic_fuzzy_skin_enabled"] });
  const order = isPrusa ? { true: "outside_in", false: "inside_out" }[yes("external_perimeters_first")] : { "inner wall/outer wall": "inside_out", "outer wall/inner wall": "outside_in" }[raw("wall_sequence")];
  row("part", "Order of walls", ["external_perimeters_first|wall_sequence"], order ? { inset_direction: order } : null);
  row("part", "Pattern on top", ["top_fill_pattern|top_surface_pattern"], raw("top_fill_pattern|top_surface_pattern") === "concentric" ? { top_bottom_pattern: "concentric" } : null);
  lacks("One thing after the other", "Everything on the bed is printed together here", isPrusa ? yes("complete_objects") : raw("print_sequence") === "by object");

  // ---- about the printer and the filament
  for (let k = 0; k < Math.max(1, count); k += 1) {
    const one = { plastic: true, filament: k }, n = (names, whole) => num(names, whole, k);
    row("machine", "Nozzle", ["temperature|nozzle_temperature"], { material_print_temperature: n("temperature|nozzle_temperature") || undefined }, one);
    row("machine", "Nozzle, first layer", ["first_layer_temperature|nozzle_temperature_initial_layer"], { material_print_temperature_layer_0: n("first_layer_temperature|nozzle_temperature_initial_layer") || undefined }, one);
    // Without this it only blows where a layer takes no time, which Cura has other settings for.
    const blows = !isPrusa || n("fan_always_on") !== 0;
    row("machine", "Fan", ["min_fan_speed|fan_min_speed"], blows ? { cool_fan_speed_min: n("min_fan_speed|fan_min_speed") } : null, one);
    row("machine", "Fan, at most", ["max_fan_speed|fan_max_speed"], blows ? { cool_fan_speed_max: n("max_fan_speed|fan_max_speed") } : null, one);
    const from = n("full_fan_speed_layer") || (n("disable_fan_first_layers|close_fan_the_first_x_layers") ?? NaN) + 1;
    row("machine", "Fan from layer", ["full_fan_speed_layer", "disable_fan_first_layers|close_fan_the_first_x_layers"], { cool_fan_full_layer: Math.max(1, from) }, one);
    const flow = n("extrusion_multiplier|filament_flow_ratio");
    row("machine", "Flow", ["extrusion_multiplier|filament_flow_ratio"], { material_flow: flow > 0 ? flow * 100 : undefined }, one);
    row("machine", "Retraction", ["filament_retract_length|filament_retraction_length", "retract_length|retraction_length"], { retraction_amount: n("filament_retract_length|filament_retraction_length") ?? n("retract_length|retraction_length") }, one);
    row("machine", "Retraction speed", ["filament_retract_speed|filament_retraction_speed", "retract_speed|retraction_speed"], { retraction_speed: (n("filament_retract_speed|filament_retraction_speed") ?? n("retract_speed|retraction_speed")) || undefined }, one);
    if (count < 2) known.add("filament_type");
  }
  // One bed for all: the warmest that any of them asks for.
  const bed = (names) => { const all = Array.from({ length: Math.max(1, count) }, (_, k) => num(names, undefined, k)).filter((v) => v > 0); return all.length ? Math.max(...all) : undefined; }, plate = PLATES[base.curr_bed_type ?? said.curr_bed_type] ?? "hot_plate_temp";
  row("machine", "Bed", [`bed_temperature|${plate}`], { material_bed_temperature: bed(`bed_temperature|${plate}`) }, { plastic: true });
  row("machine", "Bed, first layer", [`first_layer_bed_temperature|${plate}_initial_layer`], { material_bed_temperature_layer_0: bed(`first_layer_bed_temperature|${plate}_initial_layer`) }, { plastic: true });
  // 0 is as fast as the slicer sees fit.
  const speed = (name, key, names, whole) => row("machine", name, [names], { [key]: num(names, whole) || undefined }), inner = num("perimeter_speed|inner_wall_speed"), sparse = num("infill_speed|sparse_infill_speed");
  speed("Speed of outer walls", "speed_wall_0", "external_perimeter_speed|outer_wall_speed", inner);
  speed("Speed of inner walls", "speed_wall_x", "perimeter_speed|inner_wall_speed");
  speed("Speed of infill", "speed_infill", "infill_speed|sparse_infill_speed");
  speed("Speed of the top", "speed_topbottom", "top_solid_infill_speed|top_surface_speed", num("solid_infill_speed|internal_solid_infill_speed", sparse));
  speed("Speed of supports", "speed_support", "support_material_speed|support_speed");
  if (!/%$/.test(raw("first_layer_speed|initial_layer_speed") ?? "")) speed("Speed of the first layer", "speed_print_layer_0", "first_layer_speed|initial_layer_speed");
  speed("Speed of travel", "speed_travel", "travel_speed");
  const push = (name, key, names, whole) => { const v = num(names, whole); row("machine", name, [names], v > 0 ? { [key]: v, acceleration_enabled: true } : null, { say: [key] }); }, usual = num("default_acceleration");
  push("Acceleration", "acceleration_print", "default_acceleration");
  push("Acceleration of outer walls", "acceleration_wall_0", "external_perimeter_acceleration|outer_wall_acceleration", usual);
  push("Acceleration of inner walls", "acceleration_wall_x", "perimeter_acceleration|inner_wall_acceleration", usual);
  push("Acceleration of travel", "acceleration_travel", "travel_acceleration", usual);
  const nozzle = num("nozzle_diameter");
  row("machine", "Width of lines", ["extrusion_width|line_width"], { line_width: num("extrusion_width|line_width", nozzle) || undefined });
  row("machine", "Lift when it travels", ["retract_lift|z_hop"], (() => { const up = num("retract_lift|z_hop"); return up === undefined ? null : up > 0 ? { retraction_hop_enabled: true, retraction_hop: up } : { retraction_hop_enabled: false }; })(), { say: ["retraction_hop_enabled", "retraction_hop"] });
  row("machine", "Outside wider by", ["xy_size_compensation|xy_contour_compensation"], { xy_offset: num("xy_size_compensation|xy_contour_compensation") });
  row("machine", "Holes wider by", ["xy_hole_compensation"], { hole_xy_offset: num("xy_hole_compensation") });
  const foot = num("elefant_foot_compensation");
  row("machine", "First layer wider by", ["elefant_foot_compensation"], foot === undefined ? null : { xy_offset_layer_0: -foot });
  return { rows, none, known };
}
/** Those of PrusaSlicer that have a value for each filament, with commas. */
const LISTS = new Set(["temperature", "first_layer_temperature", "bed_temperature", "first_layer_bed_temperature", "min_fan_speed", "max_fan_speed", "full_fan_speed_layer", "disable_fan_first_layers", "fan_always_on", "extrusion_multiplier", "retract_length", "retract_speed", "retract_lift", "filament_retract_length", "filament_retract_speed", "nozzle_diameter"]);

/** Cura's own, by its names. `other`: those of the second nozzle and further, a list. */
function fromCura(said, other = []) {
  const rows = [], none = [], valueOf = (v) => (/^=?\s*-?[\d.]+\s*$/.test(v) ? parseFloat(v.replace("=", "")) : /^=/.test(v) ? undefined : v === "True" ? true : v === "False" ? false : v);
  const take = (all, more) => { for (const [key, text] of Object.entries(all)) {
    if (/gcode/.test(key)) continue;
    const v = valueOf(String(text));
    if (v === undefined) none.push({ key, name: inWords(key), why: "Worked out from other settings of that printer" }); else rows.push({ name: "", sets: { [key]: v }, ...more });
  } };
  take(said, {});
  other.forEach((all, i) => take(Object.fromEntries(Object.entries(all).filter(([k, v]) => said[k] !== v)), { filament: i + 1 }));
  return { rows, none };
}

/** Whether what is painted for supports in a file counts there: only if it has any. */
const isHeldBy = ({ form, said }) => form === "cura" || !["0", "false"].includes(String(said[form === "prusa" ? "support_material" : "enable_support"] ?? "1"));

/** Everything a file says of settings, from what `read3mf` found: `{ by, printer, rows, none, code }`. `parts`: `[{ name, said }]`, each gets `given`. */
function given3mf({ form, by, said, other, changed, printer, codes, lost }, parts, count) {
  const isPrusa = form === "prusa", isCura = form === "cura", out = { by, printer, rows: [], none: [], code: codes };
  const whole = isCura ? fromCura(said, other) : translated(isPrusa, said, {}, count);
  out.rows.push(...whole.rows);
  out.none.push(...whole.none, ...lost);
  // Of these somebody has said what they changed. What was not looked at there has no match.
  if (changed) for (const key of changed) if (!whole.known.has(key) && !/gcode|^compatible|_id$/.test(key)) out.none.push({ name: inWords(key), why: "No match is known in Cura" });
  for (const p of parts) {
    const called = p.name || (p.role ? "a block" : "the model");
    if (!p.said || !Object.keys(p.said).length) { p.given = []; continue; }
    const { rows, none } = isCura ? fromCura(p.said) : translated(isPrusa, p.said, said, 0);
    p.given = rows.map((r) => ({ ...r, part: called }));
    out.rows.push(...p.given);
    out.none.push(...none.map((n) => ({ ...n, name: `${n.name}, in ${called}` })));
  }
  return out;
}

/** A value as one of Cura's setting `s`: nothing if it is none. */
function asOf(s, v) {
  if (s.kind === "bool") return typeof v === "boolean" ? v : undefined;
  if (s.options) return s.options.some(([k]) => k === v) ? v : undefined;
  if (s.kind === "float" || s.kind === "int") { const n = s.kind === "int" ? Math.round(v) : Number(v); return Number.isFinite(n) && n >= (s.min ?? -Infinity) - 1e-9 && n <= (s.max ?? Infinity) + 1e-9 ? n : undefined; }
  return String(v);
}
/** Whether two values of a setting come to the same. */
const isSame = (a, b) => (typeof a === "number" && typeof b === "number" ? Math.abs(a - b) < 1e-4 : String(a).replace(/\s/g, "") === String(b).replace(/\s/g, ""));
/** A value for somebody to read. */
function inShort(s, v) {
  if (typeof v === "boolean") return v ? "on" : "off";
  if (s.options) return s.options.find(([k]) => k === v)?.[1] ?? String(v);
  if (typeof v === "number") return `${Math.round(v * 1000) / 1000}${s.unit ? (/^[%°]$/.test(s.unit) ? "" : " ") + s.unit : ""}`;
  return String(v).replace(/^\[\s*\]$/, "as usual") || "none";
}
/** Cura's categories that are about the part. Lines go by the nozzle, and how much wider or narrower things are by the printer. */
const OF_THE_PART = new Set(["resolution", "shell", "top_bottom", "infill", "support", "platform_adhesion", "meshfix", "blackmagic"]);
const isOfThePart = (s) => (OF_THE_PART.has(s.category) && !/line_width|xy_offset|speed|acceleration|jerk|temperature|flow/.test(s.key)) || /^magic_fuzzy/.test(s.key);
