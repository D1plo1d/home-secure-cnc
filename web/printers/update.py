#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Brings `klipper.json` up to date: what Klipper knows of printers as they are sold,
and the little that is taken from Marlin for others (`marlin.py`).

    web/printers/update.py <klipper> <MarlinFirmware/Configurations> <MarlinFirmware/Marlin>

Those are checkouts of github.com/Klipper3d/klipper and of the two at Marlin's, the
first of these with its whole history.

Of each what is about the machine is kept, as `hs_cnc::Settings` reads it, and apart from that
(`wires`) how its own board is wired, for who keeps that: `hs_cnc::BoardConfig`. `boards` has
the same for the boards that are sold by themselves. `of`
has the files for one of Cura's printers, by `name` if there are several it can be;
`ask` has what a person has to say all the same, and `set` what is different on it. Of
pins, `settings` has only whether they work the other way round. `stalls` has the axes that find
their end by hitting it, which needs a switch here.
"""
import json, pathlib, re, subprocess, sys
import marlin

# Cura's name for a printer, and the file that Klipper has for exactly that printer:
# never one for its sister, however much alike they are. What is not known is asked for.
SAME = """
alfawise_u30 alfawise-u30-2018            anet3d_a8 anet-a8-2017                anet3d_a8_plus anet-a8-2019
anet3d_e10 anet-e10-2018                  anet3d_e16 anet-e16-2019              anycubic_4max anycubic-4max-2018
anycubic_i3_mega anycubic-i3-mega-2017    anycubic_kobra_go anycubic-kobra-go-2022
anycubic_kobra_plus anycubic-kobra-plus-2022  anycubic_vyper anycubic-vyper-2021
biqu_bx_abl biqu-bx-2021                  bq_hephestos bq-hephestos-2014        creality_cr10 creality-cr10-2017
creality_cr10mini creality-cr10mini-2017  creality_cr20 creality-cr20-2018      creality_cr6se creality-cr6se-2021
creality_ender2 creality-ender2-2017      creality_ender3max creality-ender3max-2021
creality_ender3pro creality-ender3pro-2020  creality_ender3s1 creality-ender3-s1-2021  creality_ender3s1plus creality-ender3-s1plus-2022
creality_ender3s1pro creality-ender3-s1-2021  creality_ender3v2neo creality-ender3-v2-neo-2022  creality_ender5 creality-ender5-2019
creality_ender5plus creality-ender5plus-2019  creality_ender5s1 creality-ender5-s1-2023  creality_ender6 creality-ender6-2020
creality_sermoond1 creality-sermoonD1-2021  elegoo_neptune_2 elegoo-neptune2-2021  elegoo_neptune_2s elegoo-neptune2-2021
elegoo_neptune_3pro elegoo-neptune3-pro-2023  eryone_er20 eryone-er20-2021
geeetech_A10 geeetech-A10T-A20T-2021      geeetech_A20 geeetech-A10T-A20T-2021
kingroon_kp3s kingroon-kp3s-2020          longer_lk4pro longer-lk4-pro-2019     longer_lk4x longer-lk4x-2022
monoprice_select_mini_v1 monoprice-select-mini-v1-2016  monoprice_select_mini_v2 monoprice-select-mini-v2-2018
ratrig_vminion ratrig-v-minion-2021       sovol_sv01 sovol-sv01-2020            SV01 sovol-sv01-2020
sovol_sv05 sovol-sv05-2022                sovol_sv06 sovol-sv06-2022            sovol_sv06_plus sovol-sv06-plus-2023
tevo_tarantula_pro tevo-tarantula-pro-2020  two_trees_sapphirepro twotrees-sapphire-pro-sp-3-2020
anycubic_kossel_pulley anycubic-kossel-2016  anycubic_kossel_linear_plus anycubic-kossel-plus-2017
flsun_q5 flsun-q5-2020                    flsun_qq_s flsun-qqs-2020             mp_mini_delta monoprice-mini-delta-2017
vertex_delta_k8800 velleman-k8800-2017    creality_cr30 creality-cr30-2021
wanhao_i3mini wanhao-duplicator-i3-mini-2017
""".split()
# Where Cura has one name for several, a person says which of them it is. The others of
# that name nobody has written down.
WHICH = {
    "creality_ender3": {"Ender-3 (2018)": "creality-ender3-2018", "Ender-3 V2": "creality-ender3-v2-2020"},
    "creality_sermoonv1": {"Sermoon V1": "creality-sermoonV1-2022"},
    "eryone_thinker": {"Thinker Series V2": "eryone-thinker-series-v2-2020"},
    "makergear_m2": {"M2 with the V3A extruder (2012)": "makergear-m2-2012", "M2 with the V4 extruder (2016)": "makergear-m2-2016"},
    "tronxy_x5sa": {"X5SA": "tronxy-x5sa-v6-2019", "X5SA Pro": "tronxy-x5sa-pro-2020"},
    "tronxy_xy2pro": {"XY-2 Pro": "tronxy-xy-2-Pro-2020"},
    "two_trees_sapphireplus": {"Sapphire Plus V1": "twotrees-sapphire-plus-sp-5-v1-2020", "Sapphire Plus V1.1": "twotrees-sapphire-plus-sp-5-v1.1-2021"},
    "wanhao_d9": {"Duplicator 9 MK1": "wanhao-duplicator-9-2018"},
    "wanhao_i3": {"Duplicator i3 v2.1": "wanhao-duplicator-i3-v2.1-2017"},
    "wanhao_i3plus": {"Duplicator i3 Plus": "wanhao-duplicator-i3-plus-2017", "Duplicator i3 Plus Mark II": "wanhao-duplicator-i3-plus-mark2-2019"},
}
# What is not certain, so a person has to say. The files say themselves that everybody
# has to measure some of it. For deltas the owner wants the arms to be exact: they were
# compared with Marlin's settings (github.com/MarlinFirmware/Configurations, 1056533),
# and those that differ are asked for.
ASK = {
    "anycubic_vyper": "extruder.rotation_distance",       # "has to be calibrated by everyone"
    "creality_ender3max": "extruder.rotation_distance",   # "Calibrate"
    "bq_hephestos": "extruder.rotation_distance",         # one that was measured on one printer
    "creality_ender5": "stepper_z.rotation_distance",     # 8, or 4 "after late 2019"
    "elegoo_neptune_2s": "extruder.rotation_distance",    # "23.809 as a base before calibration"
    "geeetech_A10": "extruder.rotation_distance extruder.control heater_bed.control",  # "needs to be optimized", "recalibrate"
    "geeetech_A20": "extruder.rotation_distance extruder.control heater_bed.control",
    "anycubic_kossel_pulley": "stepper_a.arm_length printer.delta_radius",       # Marlin: 218 and 97, not 229.4 and 99.8
    "anycubic_kossel_linear_plus": "stepper_a.arm_length printer.delta_radius",  # Marlin: 267 or 250, not 269
    "flsun_qq_s": "printer.delta_radius printer.print_radius",                   # Marlin: 140.8 and 130, not 130 and 125
    "vertex_delta_k8800": "printer.delta_radius",                                # Marlin works out another
}
# What a file says in a remark is different on one of the printers it is for.
SET = {
    "creality_ender3s1pro": {"extruder.max_temp": "300", "heater_bed.max_temp": "110"},
    "geeetech_A20": {"stepper_x.position_max": "250", "stepper_y.position_max": "250", "stepper_z.position_max": "250"},
}
KEEP = {
    "stepper_": "microsteps rotation_distance gear_ratio full_steps_per_rotation dir_pin endstop_pin position_endstop position_min position_max homing_speed second_homing_speed homing_retract_dist homing_positive_dir arm_length angle",
    "extruder": "microsteps rotation_distance gear_ratio full_steps_per_rotation dir_pin nozzle_diameter sensor_type control pid_kp pid_ki pid_kd max_delta min_temp max_temp max_power smooth_time pressure_advance pressure_advance_smooth_time filament_diameter max_extrude_only_velocity max_extrude_only_accel instantaneous_corner_velocity",
    "heater_bed": "sensor_type control pid_kp pid_ki pid_kd max_delta min_temp max_temp max_power smooth_time",
    "printer": "kinematics max_velocity max_accel max_z_velocity max_z_accel square_corner_velocity minimum_cruise_ratio delta_radius print_radius minimum_z_position",
    "probe": "pin x_offset y_offset z_offset speed",
    "bltouch": "x_offset y_offset z_offset speed",
    "bed_mesh": "mesh_min mesh_max probe_count mesh_radius round_probe_count fade_start fade_end",
    "safe_z_home": "home_xy_position",
    "fan": "max_power kick_start_time off_below",
    "heater_fan": "heater heater_temp fan_speed max_power kick_start_time off_below",
    "verify_heater": "max_error check_gain_time hysteresis heating_gain",
    "idle_timeout": "timeout",
    "thermistor": "temperature1 resistance1 temperature2 resistance2 temperature3 resistance3 beta",
}

# What Klipper takes if nothing is said of a fan.
USUAL = {"heater_fan.heater_temp": "50.0", "heater_fan.fan_speed": "1.0", "heater_fan.max_power": "1.0", "fan.max_power": "1.0", "fan.kick_start_time": "0.100", "heater_fan.kick_start_time": "0.100"}

def short(path):
    out, section, keys, stalls = {}, None, [], []
    for line in path.read_text().splitlines():
        line = re.split(r"\s*[#;]", line)[0].rstrip()
        if m := re.match(r"\[(.+?)\]", line):
            section = m[1] if not re.fullmatch(r"stepper_[^xyzabc].*|stepper_.\d", m[1]) else None
            name = "stepper_" if section and section.startswith("stepper_") else section
            if name and name.split()[0] in ("thermistor", "heater_fan", "verify_heater"): name = name.split()[0]
            keys = KEEP.get(name, "").split()
            if keys: out.setdefault(section, {})
        elif section and keys and (m := re.match(r"(\w+)\s*[:=]\s*(.+)", line)):
            key, value = m[1].lower(), m[2].strip()
            if key not in keys: continue
            # What everybody has, and what is taken for granted (`hs_cnc::Settings`).
            if key == "filament_diameter" and float(value) == 1.75: continue
            if key == "heater" and value == "extruder" or value == USUAL.get(f"{name}.{key}"): continue
            if key == "dir_pin": value = "!" if value.lstrip("^~").startswith("!") else ""
            if key in ("endstop_pin", "pin"):
                if "z_virtual_endstop" in value: value = "probe:z_virtual_endstop"
                # It feels that its motor stalls. That needs a switch here.
                elif "virtual_endstop" in value: stalls.append(section[-1].upper()); value = "^!"
                else: value = "^!" if value.lstrip("^~").startswith("!") else "^"
            if value: out[section][key] = value
    # Of these there is nothing to say if nothing is said.
    for section in [s for s in out if s.split()[0] in ("fan", "heater_fan", "verify_heater", "idle_timeout") and not out[s]]: del out[section]
    # What a clip-on probe is good for only somebody with one in their hand can say.
    if out["printer"]["kinematics"] == "delta":
        for section in ("probe", "bed_mesh"): out.pop(section, None)
    order = ["printer", *(f"stepper_{axis}" for axis in "xyzabc"), "extruder", "heater_bed", "probe", "bltouch", "bed_mesh", "safe_z_home", "fan", "idle_timeout", *(s for s in out if " " in s)]
    text = "".join(f"[{s}]\n" + "".join(f"{k}: {v}\n" for k, v in out[s].items()) for s in order if s in out)
    return text, stalls

# What a board does, and of what is in `short` already the settings that are about the wires.
WIRED = r"(stepper_\w+|extruder\d*|heater_bed|probe|bltouch|fan|tmc2208 .*|tmc2209 .*|(extruder_stepper|heater_fan|controller_fan|fan_generic|static_digital_output|output_pin|filament_switch_sensor|temperature_sensor|led|thermistor) .*)"
OWN = r"\w*_pins?|pins?|microsteps|pullup_resistor|inline_resistor|cycle_time|pwm_cycle_time|hardware_pwm"
# What sets how strong its motors are, and is told how over other wires.
TELLS = r"(ad5206|mcp4451|mcp4728|mcp4018|dac084S085|sx1509|pca9533|pca9632|replicape|tmc2130|tmc2240|tmc2660|tmc5160)\b"

def wires(path, short, boards=False):
    """How its own board is wired, or nothing if that cannot be done."""
    out, section, aliases, key = {}, None, {}, None
    for line in path.read_text().splitlines():
        line = re.split(r"\s*#|\s;", line)[0].rstrip()
        if m := re.match(r"\[(.+?)\]", line):
            section, key = m[1], None
            if re.match(TELLS, section): return None
            if section == "probe" and "delta" in short: continue
            if re.fullmatch(WIRED, section) and not (boards and re.match("thermistor|filament|probe|bltouch", section)): out.setdefault(section, {})
        elif section and (m := re.match(r"(\w+)\s*[:=]\s*(.*)", line)): key = m[1].lower(); value = m[2].strip()
        elif key and line.strip(): value = line.strip()
        else: continue
        if key is None: continue
        if section.startswith("board_pins") and key.startswith("aliases"):
            aliases |= dict(one.split("=", 1) for one in re.sub(r"\s", "", value).split(",") if "=" in one)
        elif section in out:
            if (f"[{section}]" in short or boards) and not re.fullmatch(OWN, key): continue
            out[section][key] = f"{out[section][key]} {value}" if key in out[section] and not value.startswith("[") and out[section][key].endswith(",") else value
    # How warm the chip of its board is.
    for section in [s for s, at in out.items() if at.get("sensor_type", "").startswith("temperature_")]: del out[section]
    for at in out.values():
        for key in at:
            if re.fullmatch(OWN, key): at[key] = re.sub(r"[\w<>]+", lambda m: aliases.get(m[0], m[0]), at[key])
    text = "[mcu]\nserial: /dev/ttyAMA0\n" + "".join(f"[{s}]\n" + "".join(f"{k}: {v}\n" for k, v in at.items()) for s, at in out.items() if at)
    # A pin of another board, or that is not one.
    return None if re.search(r"_pin: [\^~! ]*(\w+:(?!z_virtual|virtual)|<)", text.replace("probe:", "").replace("tmc2209_", "").replace("tmc2208_", "")) else text

checkout = pathlib.Path(sys.argv[1])
here = pathlib.Path(__file__).parent
of = {id: [{"config": name}] for id, name in zip(SAME[::2], SAME[1::2])}
of |= {id: [{"name": name, "config": config} for name, config in which.items()] for id, which in WHICH.items()}
for id, ask in ASK.items():
    for one in of[id]: one["ask"] = ask.split()
for id, values in SET.items():
    for one in of[id]: one["set"] = values
theirs = marlin.Marlin(sys.argv[2], sys.argv[3])
for (id, *name), folders in marlin.lines(marlin.SAME).items():
    assert not any("config" in one for one in of.get(id, [])), id
    of.setdefault(id, []).append({**({"name": name[0]} if name else {}), "marlin": theirs.printer(folders)})
configs = {}
for name in sorted({one["config"] for which in of.values() for one in which if "config" in one}):
    text, stalls = short(checkout / "config" / f"printer-{name}.cfg")
    wired = wires(checkout / "config" / f"printer-{name}.cfg", text)
    configs[name] = {"settings": text, **({"wires": wired} if wired else {}), **({"stalls": stalls} if stalls else {})}
boards = {path.stem.removeprefix("generic-"): text for path in sorted((checkout / "config").glob("generic-*.cfg")) if (text := wires(path, "", True))}
commit = subprocess.run(["git", "-C", checkout, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
(here / "klipper.json").write_text(json.dumps({"from": f"https://github.com/Klipper3d/klipper at {commit}, config/, and https://github.com/MarlinFirmware/Configurations at {theirs.commit}, config/examples/, both GPL 3", "of": of, "configs": configs, "boards": boards}, indent=1, ensure_ascii=False) + "\n")
print(sum("config" in which[0] for which in of.values()), "printers from Klipper,", sum("marlin" in which[0] for which in of.values()), "from Marlin,", len(configs), "configs,", sum("probe:z" in c["settings"] for c in configs.values()), "with a probe,", sum("wires" in c for c in configs.values()), "with their wires,", len(boards), "boards")
