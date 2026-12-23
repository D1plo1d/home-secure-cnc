#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Brings `klipper.json` up to date: what Klipper knows of printers as they are sold.

    web/printers/update.py <a checkout of https://github.com/Klipper3d/klipper>

Of each only what is about the machine is kept, as `hs_cnc::Settings` reads it. Of
pins, only whether they work the other way round. `stalls` has the axes that find
their end by hitting it, which needs a switch here.
"""
import json, pathlib, re, subprocess, sys

# Cura's name for a printer, and the file with Klipper's settings for it.
SAME = """
alfawise_u30 alfawise-u30-2018            anet3d_a8 anet-a8-2019                anet3d_a8_plus anet-a8-2019
anet3d_e10 anet-e10-2018                  anet3d_e16 anet-e16-2019              anycubic_4max anycubic-4max-2018
anycubic_i3_mega anycubic-i3-mega-2017    anycubic_i3_mega_s anycubic-i3-mega-2017  anycubic_kobra_go anycubic-kobra-go-2022
anycubic_kobra_plus anycubic-kobra-plus-2022  anycubic_vyper anycubic-vyper-2021  artillery_genius artillery-genius-pro-2022
artillery_sidewinder_x1 artillery-sidewinder-x2-2022  biqu_b1_abl biqu-b1-se-plus-2022  biqu_bx_abl biqu-bx-2021
bq_hephestos bq-hephestos-2014            creality_cr10 creality-cr10s-2017     creality_cr10mini creality-cr10mini-2017
creality_cr10smart creality-cr10-smart-pro-2022  creality_cr20 creality-cr20-2018  creality_cr6se creality-cr6se-2021
creality_ender2 creality-ender2-2017      creality_ender3 creality-ender3-v2-2020  creality_ender3max creality-ender3max-2021
creality_ender3pro creality-ender3pro-2020  creality_ender3s1 creality-ender3-s1-2021  creality_ender3s1plus creality-ender3-s1plus-2022
creality_ender3s1pro creality-ender3-s1-2021  creality_ender3v2neo creality-ender3-v2-neo-2022  creality_ender5 creality-ender5pro-2020
creality_ender5plus creality-ender5plus-2019  creality_ender5s1 creality-ender5-s1-2023  creality_ender6 creality-ender6-2020
creality_sermoond1 creality-sermoonD1-2021  creality_sermoonv1 creality-sermoonV1-2022  elegoo_neptune_2 elegoo-neptune2-2021
elegoo_neptune_2s elegoo-neptune2-2021    elegoo_neptune_3pro elegoo-neptune3-pro-2023  eryone_er20 eryone-er20-2021
eryone_thinker eryone-thinker-series-v2-2020  geeetech_A10T geeetech-A10T-A20T-2021  geeetech_A20T geeetech-A10T-A20T-2021
kingroon_kp3s kingroon-kp3s-2020          longer_lk4pro longer-lk4-pro-2019     longer_lk4x longer-lk4x-2022
makergear_m2 makergear-m2-2016            monoprice_select_mini_v1 monoprice-select-mini-v1-2016
monoprice_select_mini_v2 monoprice-select-mini-v2-2018  ratrig_vminion ratrig-v-minion-2021  sovol_sv01 sovol-sv01-2020
SV01 sovol-sv01-2020                      sovol_sv05 sovol-sv05-2022            sovol_sv06 sovol-sv06-2022
sovol_sv06_plus sovol-sv06-plus-2023      tevo_tarantula_pro tevo-tarantula-pro-2020  tronxy_x5sa tronxy-x5sa-pro-2020
tronxy_xy2pro tronxy-xy-2-Pro-2020        two_trees_sapphireplus twotrees-sapphire-plus-sp-5-v1.1-2021
two_trees_sapphirepro twotrees-sapphire-pro-sp-3-2020
wanhao_d9 wanhao-duplicator-9-2018    wanhao_i3 wanhao-duplicator-i3-v2.1-2017
anycubic_kossel_pulley anycubic-kossel-2016  anycubic_kossel_linear_plus anycubic-kossel-plus-2017
flsun_q5 flsun-q5-2020                    flsun_qq_s flsun-qqs-2020             mp_mini_delta monoprice-mini-delta-2017
mp_mini_delta_v2 monoprice-mini-delta-2017  creality_cr30 creality-cr30-2021
wanhao_i3mini wanhao-duplicator-i3-mini-2017  wanhao_i3plus wanhao-duplicator-i3-plus-2017
""".split()
KEEP = {
    "stepper_": "microsteps rotation_distance gear_ratio full_steps_per_rotation dir_pin endstop_pin position_endstop position_min position_max homing_speed second_homing_speed homing_retract_dist homing_positive_dir arm_length angle",
    "extruder": "microsteps rotation_distance gear_ratio full_steps_per_rotation dir_pin nozzle_diameter sensor_type pullup_resistor control pid_kp pid_ki pid_kd min_temp max_temp max_power pressure_advance",
    "heater_bed": "sensor_type pullup_resistor control pid_kp pid_ki pid_kd min_temp max_temp max_power",
    "printer": "kinematics max_velocity max_accel max_z_velocity max_z_accel square_corner_velocity delta_radius print_radius minimum_z_position",
    "probe": "pin x_offset y_offset z_offset speed",
    "bltouch": "x_offset y_offset z_offset speed",
    "bed_mesh": "mesh_min mesh_max probe_count mesh_radius round_probe_count fade_start fade_end",
    "safe_z_home": "home_xy_position",
}

def short(path):
    out, section, keys, stalls = {}, None, [], []
    for line in path.read_text().splitlines():
        line = re.split(r"\s*[#;]", line)[0].rstrip()
        if m := re.match(r"\[(.+?)\]", line):
            section = m[1] if not re.fullmatch(r"stepper_[^xyzabc].*|stepper_.\d", m[1]) else None
            name = "stepper_" if section and section.startswith("stepper_") else section
            keys = KEEP.get(name, "").split()
            if keys: out.setdefault(section, {})
        elif section and keys and (m := re.match(r"(\w+)\s*[:=]\s*(.+)", line)):
            key, value = m[1].lower(), m[2].strip()
            if key not in keys: continue
            if key == "dir_pin": value = "!" if value.lstrip("^~").startswith("!") else ""
            if key in ("endstop_pin", "pin"):
                if "z_virtual_endstop" in value: value = "probe:z_virtual_endstop"
                # It feels that its motor stalls. That needs a switch here.
                elif "virtual_endstop" in value: stalls.append(section[-1].upper()); value = "^!"
                else: value = "^!" if value.lstrip("^~").startswith("!") else "^"
            # Its own thermistor, which its file describes as the usual one.
            if value == "Kingroon_B3950": value = "Generic 3950"
            if value: out[section][key] = value
    if "input" in out: del out["input"]
    order = ["printer", *(f"stepper_{axis}" for axis in "xyzabc"), "extruder", "heater_bed", "probe", "bltouch", "bed_mesh", "safe_z_home"]
    text = "".join(f"[{s}]\n" + "".join(f"{k}: {v}\n" for k, v in out[s].items()) for s in order if s in out)
    return text, stalls

checkout = pathlib.Path(sys.argv[1])
here = pathlib.Path(__file__).parent
of = dict(zip(SAME[::2], SAME[1::2]))
configs = {}
for name in sorted(set(of.values())):
    text, stalls = short(checkout / "config" / f"printer-{name}.cfg")
    configs[name] = {"settings": text, **({"stalls": stalls} if stalls else {})}
commit = subprocess.run(["git", "-C", checkout, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
(here / "klipper.json").write_text(json.dumps({"from": f"https://github.com/Klipper3d/klipper at {commit}, config/, GPL 3", "of": of, "configs": configs}, indent=1, ensure_ascii=False) + "\n")
print(len(of), "printers,", len(configs), "configs,", sum("probe:z" in c["settings"] for c in configs.values()), "with a probe")
