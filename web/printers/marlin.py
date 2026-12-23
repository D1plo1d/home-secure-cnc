#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""What Marlin's published settings say of printers that Klipper has no file for.

`update.py` puts it into `klipper.json`. Run by itself, it shows for the printers that
both know how often the two agree, which is why only this little is taken:

    web/printers/marlin.py <klipper> <MarlinFirmware/Configurations> <MarlinFirmware/Marlin>

At commits 1056533 and db1a25b: how the head moves is the same on all 54 printers that
both have, and the end that X, Y and Z look for on all 48 that are no deltas. The steps
per mm of X are the same on 42 of 44. The X5SA has twice as many in Klipper, as its board
makes steps half as big, which is why the microsteps of the old board are asked for. On
the A8 Plus one of the two is wrong, so a person sees each axis move 10 mm before it gets
anything to make.

All else is what somebody liked, or measured on their own printer. Of the extruders' steps
13 of 47 are the same, of the PID numbers 5 of 38, of the fastest speeds 14 of 49, of the
hottest a nozzle may get 6 of 51, of the places of the switches about half, and of the arms
of deltas 4 of 6. That is asked for, as before.
"""
import json, pathlib, re, subprocess, sys

# Cura's name for a printer, and where Marlin has exactly that printer: often once for
# each board that people put in, which then have to say the same.
SAME = """
alfawise_u20: Alfawise/U20, Alfawise/U20-bltouch
anet3d_a2: Anet/A2
anet3d_a2_plus: Anet/A2plus
anet3d_a6: Anet/A6
anet3d_et4: Anet/ET4
anet3d_et4_pro: Anet/ET4-Pro
anet3d_et4_x: Anet/ET4X
anet3d_et5: Anet/ET5
anet3d_et5_x: Anet/ET5X
anycubic_chiron: AnyCubic/Chiron
anycubic_kobra_max: AnyCubic/KobraMax
anycubic_mega_zero: AnyCubic/Mega Zero
predator: delta/Anycubic/Predator
artillery_genius: Artillery/Genius
artillery_hornet: Artillery/Hornet
artillery_sidewinder_x1: Artillery/Sidewinder X1/V1
biqu_b1: BIQU/B1
biqu_hurakan: BIQU/Hurakan
bq_hephestos_2: BQ/Hephestos_2
bq_witbox: BQ/WITBOX
cartesio: Cartesio
creality_cr10max: Creality/CR-10 Max
creality_cr10s4: Creality/CR-10 S4
creality_cr10s5: Creality/CR-10 S5
creality_ender4: Creality/Ender-4
dagoma_discoultimate: Dagoma/Disco Ultimate
eazao_zero: Eazao/Zero
folgertech_FT-5 | FT-5 R2: FolgerTech/FT-5 R2
geeetech_A10M: Geeetech/A10M
geeetech_A10Pro: Geeetech/A10PRO
geeetech_A10T: Geeetech/A10T
geeetech_A20M: Geeetech/A20M
geeetech_A20T: Geeetech/A20T
geeetech_a30: Geeetech/A30
geeetech_A30M: Geeetech/A30M
geeetech_A30T: Geeetech/A30T
geeetech_E180: Geeetech/E180
geeetech_GiantArmD200: Geeetech/D200
geeetech_MeCreator: Geeetech/Me_creator
geeetech_MeCreator2: Geeetech/MeCreator2
geeetech_MeDucer: Geeetech/Me_ducer
geeetech_I3ProB: Geeetech/Prusa i3 Pro B
geeetech_I3ProC: Geeetech/Prusa i3 Pro C
geeetech_I3ProW: Geeetech/Prusa i3 Pro W
gmax15plus: gCreate/gMax1.5+
hms434: HMS434
jgaurora_a1: JGAurora/A1
jgaurora_a5 | A5: JGAurora/A5
jgaurora_a5 | A5S: JGAurora/A5S
jgaurora_jgmaker_magic: JGAurora/Magic
kingroon_kp3: Kingroon/KP3
kingroon_kp3s_pro: Kingroon/KP3S_Pro
kossel_mini: delta/kossel_mini
kossel_pro: delta/kossel_pro
longer_lk5: Longer/LK5
makerbotreplicator: MakerBot/Replicator Single, MakerBot/Replicator Dual
malyan_m180: Malyan/M180
malyan_m200: Malyan/M200
prusa_i3_mk3 | i3 MK3S: Prusa/MK3, Prusa/MK3S-BigTreeTech-BTT002
renkforce_rf100: Renkforce/RF100
renkforce_rf100_v2: Renkforce/RF100v2
renkforce_rf100_xl: Renkforce/RF100XL
rigidbot: RigidBot
SV02: Sovol/SV-02
SV03: Sovol/SV-03
sovol_sv03: Sovol/SV-03
tevo_tarantula: Tevo/Tarantula
tevo_tornado: Tevo/Tornado
tronxy_d01: Tronxy/D01
two_trees_bluer: Two Trees/BlueR
two_trees_bluerplus: Two Trees/BlueR Plus
ultimaker2: Ultimaker/Ultimaker 2
ultimaker_original: Ultimaker/Ultimaker Original (1.5.7)
vertex_k8400: Velleman/K8400/Single-head
vertex_k8400_dual: Velleman/K8400/Dual-head
wanhao_d4s: Wanhao/Duplicator 4S
wanhao_d6: Wanhao/Duplicator 6
weedo_tina2: Weedo/Tina2
"""
# The same for some of those that Klipper has a file for, to compare.
BOTH = """
anet3d_a8: Anet/A8
anet3d_a8_plus: Anet/A8plus
anet3d_e10: Anet/E10
anet3d_e16: Anet/E16
anycubic_i3_mega: AnyCubic/i3 Mega
anycubic_vyper: AnyCubic/Vyper
biqu_bx_abl: BIQU/BX
bq_hephestos: BQ/Hephestos
creality_cr10: Creality/CR-10
creality_cr10mini: Creality/CR-10 Mini
creality_cr20: Creality/CR-20
creality_cr30: Creality/CR-30 PrintMill
creality_cr6se: Creality/CR-6 SE
creality_ender2: Creality/Ender-2
creality_ender3 | Ender-3 (2018): Creality/Ender-3
creality_ender3 | Ender-3 V2: Creality/Ender-3 V2
creality_ender3max: Creality/Ender-3 Max
creality_ender3pro: Creality/Ender-3 Pro
creality_ender3s1: Creality/Ender-3 S1
creality_ender3s1plus: Creality/Ender-3 S1 Plus
creality_ender3s1pro: Creality/Ender-3 S1 Pro
creality_ender3v2neo: Creality/Ender-3 V2 Neo
creality_ender5: Creality/Ender-5
creality_ender5plus: Creality/Ender-5 Plus
creality_ender5s1: Creality/Ender-5 S1
creality_ender6: Creality/Ender-6
creality_sermoond1: Creality/Sermoon D1
creality_sermoonv1 | Sermoon V1: Creality/Sermoon V1
elegoo_neptune_2: Elegoo/Neptune 2
elegoo_neptune_3pro: Elegoo/Neptune 3 Pro
eryone_thinker | Thinker Series V2: Eryone/Thinker V2
geeetech_A10: Geeetech/A10
geeetech_A20: Geeetech/A20
kingroon_kp3s: Kingroon/KP3S
sovol_sv01: Sovol/SV-01
sovol_sv05: Sovol/SV-05
sovol_sv06: Sovol/SV-06
sovol_sv06_plus: Sovol/SV-06 Plus
tevo_tarantula_pro: Tevo/Tarantula Pro
tronxy_x5sa | X5SA: Tronxy/X5SA
tronxy_x5sa | X5SA Pro: Tronxy/X5SA Pro
tronxy_xy2pro | XY-2 Pro: Tronxy/XY2-Pro
two_trees_sapphirepro: Two Trees/Sapphire Pro
two_trees_sapphireplus | Sapphire Plus V1: Two Trees/Sapphire Plus
wanhao_d9 | Duplicator 9 MK1: Wanhao/Duplicator 9/MK1/300
wanhao_i3 | Duplicator i3 v2.1: Wanhao/Duplicator i3 2.1
wanhao_i3mini: Wanhao/Duplicator i3 Mini
wanhao_i3plus | Duplicator i3 Plus: Wanhao/Duplicator i3 Plus
anycubic_kossel_pulley: delta/Anycubic/Kossel
anycubic_kossel_linear_plus: delta/Anycubic/Kossel Linear Plus
flsun_q5: delta/FLSUN/Q5-nano_v1, delta/FLSUN/Q5-nano_v2
flsun_qq_s: delta/FLSUN/QQ-S
mp_mini_delta: delta/Malyan M300
vertex_delta_k8800: delta/Velleman/K8800
"""
MOVES = {"DELTA": "delta", "COREXY": "corexy", "COREYX": "corexy"}
# Ways to move that nothing here is made for.
OTHER = "COREXZ COREZX COREYZ COREZY MARKFORGED_XY MARKFORGED_YX ARTICULATED_ROBOT_ARM FOAMCUTTER_XYUV POLAR POLARGRAPH AXEL_TPARA MORGAN_SCARA MP_SCARA".split()
KEYS = ["DEFAULT_AXIS_STEPS_PER_UNIT", *(f"{a}_{k}" for a in "XYZ" for k in ("HOME_DIR", "DRIVER_TYPE", "MICROSTEPS"))]
# Marlin works these out from the drivers, which are looked at below.
TRUE, FALSE = "HAS_TRINAMIC_CONFIG AXIS_IS_TMC_CONFIG(A)", "MB(V...) HAS_DRIVER(T) HAS_E_DRIVER(T) PIN_EXISTS(V...) TEMP_SENSOR_IS_MAX_TC(V...) DGUS_UI_IS(V...) AXIS_DRIVER_TYPE_X(T) AXIS_DRIVER_TYPE_Y(T) AXIS_DRIVER_TYPE_Z(T)"

def lines(text):
    out = {}
    for line in text.strip().splitlines():
        who, where = line.split(": ")
        out[tuple(who.split(" | "))] = where.split(", ")
    return out

def number(text):
    text = re.sub(r"(?<=[\d.])[fFuUlL]\b", "", text)
    return float(eval(text)) if re.fullmatch(r"[-+*/(). \d]+", text) else None

def numbers(text): return [number(v) for v in text.strip("{} ").split(",")]

class Marlin:
    def __init__(self, configurations, marlin):
        self.root, self.macros = pathlib.Path(configurations), pathlib.Path(marlin) / "Marlin/src/core/macros.h"
        self.commit = subprocess.run(["git", "-C", configurations, "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
        # Every line that ever was how Marlin comes. Who left it so may not have looked.
        past = subprocess.run(["git", "-C", configurations, "log", "-p", "--format=", "-G", "DEFAULT_AXIS_STEPS_PER_UNIT", "--", "config/default/Configuration.h"], capture_output=True, text=True, check=True).stdout
        self.untouched = [numbers(v) for v in re.findall(r"^[-+ ]#define DEFAULT_AXIS_STEPS_PER_UNIT\s+(\{[^}]*\})", past, re.M)]
        assert self.untouched, "the whole history of the configurations is needed"

    def read(self, folder):
        """What the settings in a folder come to, worked out as a compiler does."""
        text = "".join(f"#define {m} 1\n" for m in TRUE.split()) + "".join(f"#define {m} 0\n" for m in FALSE.split())
        for name in ("Configuration.h", "Configuration_adv.h"):
            if (folder / name).exists(): text += re.sub(r"(?m)^\s*#\s*(error|include)\b.*$", "", (folder / name).read_text(errors="replace")) + "\n"
        text = f'#define __AVR__\n#include "{self.macros}"\n{text}' + "".join(f'#ifdef {k}\n@"{k}" {k}\n#endif\n' for k in [*KEYS, *MOVES, *OTHER])
        out = subprocess.run(["gcc", "-E", "-P", "-w", "-x", "c++", "-std=c++20", "-"], input=text, capture_output=True, text=True, check=True).stdout
        return {k: v.strip() for k, v in re.findall(r'^@"(\w+)"(.*)$', out, re.M)}

    def printer(self, folders):
        """How it moves, its steps per mm, the microsteps those are for, and which end each axis looks for."""
        examples = self.root / "config/examples"
        found = [self.read(at.parent) for f in folders for at in sorted((examples / f).rglob("Configuration.h"))]
        assert found, folders
        assert not any(k in one for one in found for k in OTHER), folders
        def all_say(values):
            values = list(values)
            return values[0] if all(v == values[0] for v in values) else None
        moves = all_say(next((MOVES[k] for k in MOVES if k in one), "cartesian") for one in found)
        out = {"moves": moves} if moves else {}
        # Where a tower's switches are is no question, and its steps are Marlin's example's.
        if moves == "delta": return out
        steps = []
        for i, axis in enumerate("XYZ"):
            each = [numbers(one["DEFAULT_AXIS_STEPS_PER_UNIT"]) for one in found]
            v = all_say(one[i] for one in each)
            steps.append(v if v and not any(one in self.untouched for one in each) and self.round(v, axis) else None)
        if any(steps): out["steps"] = [int(v) if v and v == int(v) else v for v in steps]
        # A driver that is told how fine its steps are makes them so. What jumpers do
        # nobody writes down: Marlin has 16 there whatever they are.
        told = {int(one[f"{a}_MICROSTEPS"]) for one in found for a in "XYZ" if re.fullmatch(r"TMC\d+", one[f"{a}_DRIVER_TYPE"]) and one[f"{a}_DRIVER_TYPE"] != "TMC2100"}
        if len(told) == 1 and any(all(re.fullmatch(r"TMC(?!2100)\d+", one[f"{a}_DRIVER_TYPE"]) for a in "XYZ") for one in found) and any(steps): out["microsteps"] = told.pop()
        ends = [all_say(int(number(one[f"{a}_HOME_DIR"])) for one in found) for a in "XYZ"]
        if any(ends): out["ends"] = ends
        return out

    @staticmethod
    def round(steps, axis):
        """Whether a belt or a screw is made like that. Otherwise somebody measured their own."""
        turn = 3200 / steps
        pitch = 0.05 if axis == "Z" else 2
        return abs(turn / pitch - round(turn / pitch)) < 1e-4

if __name__ == "__main__":
    klipper, configurations, marlin = sys.argv[1:]
    known, book = json.loads((pathlib.Path(__file__).parent / "klipper.json").read_text()), Marlin(configurations, marlin)
    same, differ, silent = {}, {}, {}
    for (id, *name), folders in lines(BOTH).items():
        config = next(one["config"] for one in known["of"][id] if one.get("name") == (name or [None])[0])
        section, has = "", {}
        for line in known["configs"][config]["settings"].splitlines():
            if line.startswith("["): section = line[1:-1]
            else: has.__setitem__(*[f"{section}.{line.split(': ')[0]}", line.split(": ")[1]])
        says = book.printer(folders)
        def compare(what, a, b):
            if b is None: silent.setdefault(what, []).append(id)
            elif a is not None: (same if a == b else differ).setdefault(what, []).append(id if a == b else (id, a, b))
        compare("moves", has["printer.kinematics"], says.get("moves"))
        for i, a in enumerate("xyz"):
            s = f"stepper_{a}."
            if s + "rotation_distance" not in has: continue
            gear = 1
            for pair in filter(None, has.get(s + "gear_ratio", "").split(",")): gear *= float(pair.split(":")[0]) / float(pair.split(":")[1])
            compare(f"steps of {a}", round(float(has.get(s + "full_steps_per_rotation", 200)) * float(has[s + "microsteps"]) * gear / float(has[s + "rotation_distance"]), 3), says.get("steps", [None] * 3)[i])
            if s + "position_endstop" in has:
                end, low, high = (float(has.get(s + k, 0)) for k in ("position_endstop", "position_min", "position_max"))
                compare(f"end of {a}", 1 if high - end < end - low else -1, says.get("ends", [None] * 3)[i])
    for what in same: print(f"{what}: {len(same[what])} the same, {len(differ.get(what, []))} not {differ.get(what, '')}; left out for {len(silent.get(what, []))}")
