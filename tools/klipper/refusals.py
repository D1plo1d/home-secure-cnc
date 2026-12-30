#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Compares which G-code Print Secure and Klipper refuse.

    refusals.py [-v]    with -v also what each says

Each line is given to both by itself, on a printer that is homed, with its nozzle warm where
that is said. What only one of the two refuses has to be in this list, with why.
"""

import json
import multiprocessing
import os
import subprocess
import sys
import tempfile

import printers
from compare import STEPS, without
from extras import for_klipper
from heat import Live

BLOCKS = {"extruder": (6, 0.012), "heater_bed": (1.5, 0.005)}
HOT = "SET_HEATER_TEMPERATURE HEATER=extruder TARGET=200\nTEMPERATURE_WAIT SENSOR=extruder MINIMUM=195"
AT = (120, 120, 10)

# What both take, or both refuse, but for what is in `ON_PURPOSE`.
LINES = [
    # Where it may go.
    "G1 X0", "G1 X250", "G1 X250.1", "G1 X-0.1", "G1 Y251", "G1 Z250", "G1 Z250.1", "G1 Z-0.1",
    "G1 Z-3", "G91\nG1 X-119\nG90", "G91\nG1 X-121\nG90", "G92 X0\nG1 X-119", "G92 X0\nG1 X-121",
    "G92 X0\nG1 X131", "SET_GCODE_OFFSET X=20\nG1 X231", "SET_GCODE_OFFSET X=20\nG1 X229",
    # What a cold nozzle may do.
    "G1 E1", "G1 X121 E0.1", "G1 E-1", "G92 E5", "G1 E0", f"{HOT}\nG1 E1 F300",
    f"{HOT}\nG1 E49 F300", f"{HOT}\nG1 E51 F300", f"{HOT}\nG1 E-51 F300", f"{HOT}\nG1 X121 E5",
    f"{HOT}\nG1 X121 E0.2", f"{HOT}\nM104 S0\nG1 E1 F300", f"{HOT}\nM104 S0\nG4 P60000\nG1 E1 F300",
    f"{HOT}\nM83\nG1 E30 F300\nG1 E30 F300", f"{HOT}\nM82\nG92 E0\nG1 E30 F300\nG1 E60 F300",
    # How hot, and what.
    "M104 S250", "M104 S269", "M104 S271", "M104 S-5", "M104 S1", "M140 S110", "M140 S111",
    "M140 S120", "M140 S-1", "M104 T0 S200", "M104 T1 S200", "M104", "M140", "M109 S0",
    "SET_HEATER_TEMPERATURE HEATER=extruder TARGET=100",
    "SET_HEATER_TEMPERATURE HEATER=extruder TARGET=271",
    "SET_HEATER_TEMPERATURE HEATER=chamber TARGET=20", "SET_HEATER_TEMPERATURE TARGET=20",
    "SET_HEATER_TEMPERATURE HEATER=extruder", "SET_HEATER_TEMPERATURE HEATER=extruder TARGET=hot",
    "TEMPERATURE_WAIT SENSOR=extruder MAXIMUM=100", "TEMPERATURE_WAIT SENSOR=extruder",
    "TEMPERATURE_WAIT SENSOR=nothing MINIMUM=1", "TEMPERATURE_WAIT MINIMUM=1",
    "TEMPERATURE_WAIT SENSOR=extruder MINIMUM=20 MAXIMUM=10", "TURN_OFF_HEATERS",
    # Fans and waits.
    "M106", "M106 S0", "M106 S255", "M106 S400", "M106 S-1", "M106 Sfast", "M107", "M106 P1 S255",
    "G4", "G4 P0", "G4 P100", "G4 P-1", "G4 Plong", "M400", "M84", "M18 X", "M84\nG1 X121", "M84\nG28\nG1 X121", "M18 X\nG1 Y121", "M118 hello", "M117 hello",
    "M117", "M105", "M114", "M115",
    # How fast.
    "G1 X121 F0", "G1 X121 F-100", "G1 X121 Ffast", "G1 X121 F1", "M220 S50", "M220 S0", "M220 S-1",
    "M221 S90", "M221 S0", "M204 S500", "M204 S0", "M204 P500 T600", "M204", "M204 P500",
    "SET_VELOCITY_LIMIT VELOCITY=100", "SET_VELOCITY_LIMIT VELOCITY=0",
    "SET_VELOCITY_LIMIT ACCEL=-1", "SET_VELOCITY_LIMIT", "SET_VELOCITY_LIMIT MINIMUM_CRUISE_RATIO=1",
    "SET_VELOCITY_LIMIT MINIMUM_CRUISE_RATIO=0.9", "SET_VELOCITY_LIMIT SQUARE_CORNER_VELOCITY=-1",
    "SET_PRESSURE_ADVANCE ADVANCE=0.1", "SET_PRESSURE_ADVANCE ADVANCE=-0.1",
    "SET_PRESSURE_ADVANCE SMOOTH_TIME=0.3", "SET_PRESSURE_ADVANCE SMOOTH_TIME=0.1",
    "SET_IDLE_TIMEOUT TIMEOUT=100", "SET_IDLE_TIMEOUT TIMEOUT=0", "SET_IDLE_TIMEOUT TIMEOUT=-1",
    # How it reads.
    "g1 x121", "G1X121", "G01 X121", "G1 X 121", "G1 X121 ; there", "; nothing", "", "   ", "N5 G1 X121",
    "N5 G1 X121*33", "G1 X", "G1 Xa", "G1 X1.2.3", "G1 X1e1", "G1 X+121", "G1 X.5", "G1 Q5", "G1",
    "G1 X121 X122", "G90 G1 X121", "G20", "G21", "G90", "G91\nG90", "M82", "M83", "G92", "G92 X", "G28 X",
    "SAVE_GCODE_STATE NAME=a\nG1 X50\nRESTORE_GCODE_STATE NAME=a",
    "RESTORE_GCODE_STATE NAME=nobody", "SET_GCODE_OFFSET Z=0.1", "SET_GCODE_OFFSET Z=low",
    "G2 X130 Y120 I5", "G2 X130 Y120", "G2 X130 R5", "G17", "G18", "G19",
    "G18\nG2 X130 Z10 I5", "G18\nG2 X130 Z10 J5", "G19\nG3 Y130 Z10 J5", "G19\nG3 Y130 Z10 I5", "G18\nG17\nG2 X130 Y120 I5",
    "T0", "T1", "M73 P5", "M862.3 P \"x\"",
    "M900 K0.05", "M205 X8", "M201 X500", "M203 X100", "G29", "NO_SUCH_COMMAND", "NO_SUCH A=1", "M999", "G99",
    "SET_FAN_SPEED FAN=x SPEED=1", "SET_PIN PIN=x VALUE=1", "SET_LED LED=x RED=1",
    "SET_STEPPER_ENABLE STEPPER=stepper_x ENABLE=0", "EXCLUDE_OBJECT NAME=a",
    "EXCLUDE_OBJECT_DEFINE NAME=a", "BED_MESH_CLEAR", "BED_MESH_PROFILE LOAD=default", "SET_DISPLAY_TEXT MSG=a",
    "PAUSE", "RESUME", "M600", "M0", "M1", "M2", "M30", "M112", "QUERY_ENDSTOPS", "STATUS", "HELP", "ECHO a",
    "GET_POSITION", "SET_KINEMATIC_POSITION X=100",
    "FORCE_MOVE STEPPER=stepper_x DISTANCE=1 VELOCITY=5", "STEPPER_BUZZ STEPPER=stepper_x",
    "SET_INPUT_SHAPER SHAPER_FREQ_X=50", "SET_INPUT_SHAPER SHAPER_TYPE_X=\"ei(v_tol=0.02)\"",
    "SET_INPUT_SHAPER SHAPER_TYPE_X=\"ei(v_tol=2)\"", "SET_INPUT_SHAPER SHAPER_TYPE_X=\"mzv(n=4,t=1.1)\"",
    "SET_INPUT_SHAPER SHAPER_TYPE_X=\"zv(n=4)\"", "SET_INPUT_SHAPER SHAPER_TYPE_X=\"mzv(n=4\"",
    "SET_INPUT_SHAPER SHAPER_TYPE_X=nobodys", "PID_CALIBRATE HEATER=extruder TARGET=150",
    "SYNC_EXTRUDER_MOTION EXTRUDER=extruder MOTION_QUEUE=",
    "SET_EXTRUDER_ROTATION_DISTANCE EXTRUDER=extruder DISTANCE=7", "ACTIVATE_EXTRUDER EXTRUDER=extruder",
    # What not every printer has. `x` nobody has.
    "SET_FAN_SPEED FAN=hall SPEED=0.5", "SET_FAN_SPEED FAN=hall SPEED=2", "SET_FAN_SPEED FAN=hall SPEED=-1",
    "SET_FAN_SPEED FAN=hall", "SET_FAN_SPEED SPEED=1", "SET_FAN_SPEED FAN=hall SPEED=a", "SET_FAN_SPEED FAN=board SPEED=1",
    "SET_PIN PIN=lamp VALUE=200", "SET_PIN PIN=lamp VALUE=256", "SET_PIN PIN=lamp VALUE=-1", "SET_PIN PIN=lamp",
    "SET_PIN PIN=relay VALUE=1", "SET_PIN PIN=relay VALUE=0.5", "SET_PIN PIN=relay VALUE=2", "SET_PIN VALUE=1",
    "SET_LED LED=strip RED=1", "SET_LED LED=strip RED=1.1", "SET_LED LED=strip GREEN=-0.1", "SET_LED LED=strip",
    "SET_LED LED=strip INDEX=3 BLUE=1", "SET_LED LED=strip INDEX=4 BLUE=1", "SET_LED LED=strip INDEX=0", "SET_LED RED=1",
    "SET_LED LED=strip INDEX=1.5", "SET_LED LED=strip RED=1 TRANSMIT=0 SYNC=0",
    "SET_SERVO SERVO=arm ANGLE=90", "SET_SERVO SERVO=arm ANGLE=500", "SET_SERVO SERVO=arm WIDTH=0.0015",
    "SET_SERVO SERVO=arm WIDTH=0", "SET_SERVO SERVO=arm", "SET_SERVO ANGLE=5", "SET_SERVO SERVO=arm ANGLE=up",
    "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=loft TARGET=30", "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=loft",
    "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=loft TARGET=91", "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=loft TARGET=0",
    "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=loft MIN_SPEED=0.9 MAX_SPEED=0.5",
    "SET_TEMPERATURE_FAN_TARGET TEMPERATURE_FAN=loft MIN_SPEED=1.5", "SET_TEMPERATURE_FAN_TARGET TARGET=30",
    "SET_HEATER_TEMPERATURE HEATER=chamber TARGET=81", "SET_HEATER_TEMPERATURE HEATER=chamber",
    "SET_HEATER_TEMPERATURE HEATER=\"heater_generic chamber\" TARGET=30",
    "TEMPERATURE_WAIT SENSOR=\"heater_generic chamber\" MINIMUM=10", "TEMPERATURE_WAIT SENSOR=chamber MINIMUM=10",
    "TEMPERATURE_WAIT SENSOR=\"temperature_fan loft\" MINIMUM=10", "TEMPERATURE_WAIT SENSOR=\"temperature_sensor loft\" MINIMUM=10",
    "M84\nG28 X\nG1 X121", "M84\nG28 X\nG1 Y121", "M84\nG28 X Y\nG1 X121 Y100", "M84\nG28 X Y\nG1 X121 Z5",
    "M84\nG28 X Y\nG2 X10 Y0 I5", "M84\nG28 X\nG2 X10 Y0 I5", "M84\nG28 X\nG91\nG1 E-1",
    # What moves the motors in other ways, and what is done to a move on its way there.
    "SET_KINEMATIC_POSITION X=100\nG1 X101", "SET_KINEMATIC_POSITION X=here", "SET_KINEMATIC_POSITION",
    "SET_KINEMATIC_POSITION X=100 SET_HOMED=X\nG1 X101", "SET_KINEMATIC_POSITION CLEAR_HOMED=XY\nG1 X101",
    "SET_KINEMATIC_POSITION CLEAR_HOMED=Z\nG1 X101", "SET_KINEMATIC_POSITION CLEAR=X\nG1 X101",
    "FORCE_MOVE STEPPER=stepper_x DISTANCE=1 VELOCITY=5 ACCEL=100", "FORCE_MOVE STEPPER=stepper_x DISTANCE=1 VELOCITY=0",
    "FORCE_MOVE STEPPER=stepper_x VELOCITY=5", "FORCE_MOVE STEPPER=stepper_x DISTANCE=1",
    "FORCE_MOVE STEPPER=stepper_q DISTANCE=1 VELOCITY=5", "FORCE_MOVE DISTANCE=1 VELOCITY=5",
    "FORCE_MOVE STEPPER=stepper_x DISTANCE=1 VELOCITY=5 ACCEL=-1", "FORCE_MOVE STEPPER=extruder DISTANCE=1 VELOCITY=5",
    "FORCE_MOVE STEPPER=stepper_x DISTANCE=1 VELOCITY=5\nG1 X121",
    "STEPPER_BUZZ STEPPER=stepper_q", "STEPPER_BUZZ", "STEPPER_BUZZ STEPPER=extruder",
    "SET_SKEW XY=141.4,141.3,100", "SET_SKEW XY=141.4,141.3", "SET_SKEW XY=a,b,c", "SET_SKEW XY=1,1,100",
    "SET_SKEW CLEAR=1", "SET_SKEW", "SET_SKEW XY=0,0,0", "SET_SKEW XY=-141.4,141.3,100", "GET_CURRENT_SKEW",
    "CALC_MEASURED_SKEW AC=141.4 BD=141.3 AD=100", "CALC_MEASURED_SKEW AC=141.4 BD=141.3", "CALC_MEASURED_SKEW AC=0 BD=1 AD=1",
    "SKEW_PROFILE LOAD=mine", "SKEW_PROFILE LOAD=nobodys", "SKEW_PROFILE", "SKEW_PROFILE REMOVE=nobodys",
    "TUNING_TOWER COMMAND=M204 PARAMETER=S START=500 FACTOR=10", "TUNING_TOWER COMMAND=M204",
    "TUNING_TOWER PARAMETER=S", "TUNING_TOWER COMMAND=M204 PARAMETER=S FACTOR=1 STEP_DELTA=1",
    "TUNING_TOWER COMMAND=M204 PARAMETER=S STEP_DELTA=1", "TUNING_TOWER COMMAND=M204 PARAMETER=S STEP_HEIGHT=1",
    "TUNING_TOWER COMMAND=M204 PARAMETER=S BAND=-1", "TUNING_TOWER COMMAND=M204 PARAMETER=S START=x",
    "TUNING_TOWER COMMAND=M204 PARAMETER=S STEP_DELTA=1 STEP_HEIGHT=1 SKIP=-1",
    "TUNING_TOWER COMMAND=NO_SUCH PARAMETER=S\nSET_KINEMATIC_POSITION X=100",
    "EXCLUDE_OBJECT", "EXCLUDE_OBJECT CURRENT=1", "EXCLUDE_OBJECT RESET=1", "EXCLUDE_OBJECT_START",
    "EXCLUDE_OBJECT_START NAME=a\nEXCLUDE_OBJECT CURRENT=1", "EXCLUDE_OBJECT_END", "EXCLUDE_OBJECT_END NAME=b",
    "EXCLUDE_OBJECT_START NAME=a\nEXCLUDE_OBJECT_END NAME=b", "EXCLUDE_OBJECT_DEFINE", "EXCLUDE_OBJECT_DEFINE RESET=1",
    "PID_CALIBRATE HEATER=nobody TARGET=150", "PID_CALIBRATE HEATER=extruder", "PID_CALIBRATE TARGET=150",
    "PID_CALIBRATE HEATER=extruder TARGET=400",
    "SAVE_CONFIG", "RESTART", "FIRMWARE_RESTART", "RESPOND MSG=a", "SET_GCODE_VARIABLE MACRO=A VARIABLE=b VALUE=1",
    "UPDATE_DELAYED_GCODE ID=a DURATION=1", "SAVE_VARIABLE VARIABLE=a VALUE=1", "Z_TILT_ADJUST",
    "QUAD_GANTRY_LEVEL", "PROBE", "BED_SCREWS_ADJUST", "SDCARD_PRINT_FILE FILENAME=a", "G10", "G11",
]


OUTSIDE = "a move that lays nothing down stops at the edge"
SUPERSET = "Klipper cannot do that"
# What only one of the two refuses, and why.
ON_PURPOSE = {
    **{line: OUTSIDE for line in (
        "G1 X250.1", "G1 X-0.1", "G1 Y251", "G1 Z250", "G1 Z250.1", "G1 Z-0.1", "G1 Z-3",
        "G91\nG1 X-121\nG90", "G92 X0\nG1 X-121", "G92 X0\nG1 X131",
        "SET_GCODE_OFFSET X=20\nG1 X231",
    )},
    **{line: "a job does not start the machine anew" for line in ("RESTART", "FIRMWARE_RESTART")},
    "ECHO a": "for people who type",
    "G20": SUPERSET,
    "G2 X130 R5": SUPERSET,
    # It wants the short name here and the whole one there.
    "SET_HEATER_TEMPERATURE HEATER=\"heater_generic chamber\" TARGET=30": SUPERSET,
    "TEMPERATURE_WAIT SENSOR=chamber MINIMUM=10": SUPERSET,
    **{line: "Klipper passes over a word where a number belongs"
       for line in ("M106 Sfast", "G4 Plong", "G1 X121 Ffast", "G1 Xa")},
}


def ours(place, config, job):
    """Why it refuses that, if it does."""
    name, steps = os.path.join(place, "ours.gcode"), os.path.join(place, "steps.bin")
    with open(name, "w") as file:
        file.write(job)
    done = subprocess.run(
        [STEPS, config, name, steps, *map(str, AT)],
        capture_output=True,
        text=True,
        env={**os.environ, "LONGEST": "300", "BLOCKS": ",".join(str(v) for pair in BLOCKS.values() for v in pair)},
    )
    if done.returncode:
        return done.stderr.strip()[-200:]
    told = json.loads(done.stdout)
    # One that waits for a person has not refused.
    return None if told["done"] or told["ended"] == "None" else told["ended"]


def theirs(live, place, config, job):
    name = os.path.join(place, "theirs.gcode")
    # Until it has had a reading or two, if that matters.
    warm = "G4 P12000\n" if HOT in job else ""
    with open(name, "w") as file:
        file.write(f"SET_KINEMATIC_POSITION X=120 Y=120 Z=10\nG90\n{warm}G1 F1500\n{job}M400\n")
    said = live.run(config=config, job=name, blocks=BLOCKS)
    if said["result"] == "exit" and not said["errors"] and not said["stopped"]:
        return None
    return str(said["errors"] or said["stopped"] or said["result"])


def some(lines):
    """What each says of these."""
    live, out = Live(), []
    config = printers.printer("cartesian", 200, 3000, z_speed=15, z_accel=300)
    config = config.replace("min_extrude_temp: 0\n", "") + (
        "[heater_bed]\nheater_pin: gpio50\nsensor_type: Generic 3950\nsensor_pin: analog1\n"
        "control: pid\npid_kp: 54\npid_ki: 0.77\npid_kd: 948\nmin_temp: 0\nmax_temp: 110\n"
        "[fan]\npin: gpio51\n"
    )
    extras = (
        "[fan_generic hall]\npin: gpio9\n[controller_fan board]\npin: gpio8\n"
        "[output_pin lamp]\npin: gpio1\npwm: True\nscale: 255\n[output_pin relay]\npin: gpio49\n"
        "[neopixel strip]\npin: gpio42\nchain_count: 3\n[servo arm]\npin: gpio56\n"
        "[temperature_fan loft]\npin: gpio57\nsensor_type: Generic 3950\nsensor_pin: gpio55\nmin_temp: 0\n"
        "max_temp: 90\ncontrol: watermark\n[heater_generic chamber]\nheater_pin: gpio7\n"
        "sensor_type: Generic 3950\nsensor_pin: gpio54\ncontrol: watermark\nmin_temp: 0\nmax_temp: 80\n"
    )
    extras += (
        "[force_move]\nenable_force_move: True\n[exclude_object]\n[skew_correction]\n"
        "[skew_correction mine]\nxy_skew: 0.001\nxz_skew: 0\nyz_skew: 0\n"
    )
    more = "[mcu]\nserial: /dev/null\n[gcode_arcs]\n[pause_resume]\n"
    with tempfile.TemporaryDirectory() as place:
        mine, other = (os.path.join(place, n) for n in ("ours.cfg", "theirs.cfg"))
        with open(mine, "w") as file:
            file.write(config + extras)
        with open(other, "w") as file:
            file.write(without(config, "home_secure") + more + for_klipper(extras))
        for line in lines:
            out.append((line, ours(place, mine, line + "\n"), theirs(live, place, other, line + "\n")))
    return out


def main():
    told, bad = "-v" in sys.argv, 0
    with multiprocessing.Pool() as pool:
        for part in pool.imap(some, [LINES[i : i + 10] for i in range(0, len(LINES), 10)]):
            for line, us, them in part:
                differs = bool(us) != bool(them)
                wrong = differs != (line in ON_PURPOSE)
                bad += wrong
                if told or wrong:
                    print("WRONG" if wrong else "     ", repr(line.replace(HOT, "HOT")), "|", us, "|",
                          them, flush=True)
    print(f"{len(LINES)} lines, {len(ON_PURPOSE)} of which only one refuses, on purpose. {bad} wrong")
    return int(bad > 0)


if __name__ == "__main__":
    sys.exit(main())
