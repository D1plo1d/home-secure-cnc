#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Stands in for the part of a Bambu Lab printer that is neither its MQTT server nor its FTP
server: it says how it stands, does as it is told, and looks into the files that it gets.

    bambu.py <host> <port> <serial> <access code> <folder that FTP puts files in> <printed>

`;WAIT` and `;BREAK` in a file do the same as in klippy.py. A file of the name
`without-developer-mode` it does not print, as if that were off.
"""
import json
import re
import sys
import threading
import time
import zipfile

import paho.mqtt.client as mqtt

HOST, PORT, SERIAL, CODE, FILES, PRINTED = sys.argv[1:7]
STATE = {"gcode_state": "IDLE", "subtask_name": "", "mc_percent": 0, "layer_num": 0,
         "mc_remaining_time": 0, "nozzle_temper": 24.5, "nozzle_target_temper": 0,
         "bed_temper": 23.1, "bed_target_temper": 0, "spd_mag": 100, "spd_lvl": 2,
         "print_error": 0, "padding": "x" * 20000,
         # An AMS with blue, nothing, white and something that it does not know, an AMS HT, and a
         # holder.
         "ams": {"ams": [{"id": "0", "humidity": "4", "tray": [
             {"id": "0", "tray_type": "PLA", "tray_color": "0000FFFF"}, {"id": "1"},
             {"id": "2", "tray_type": "PLA", "tray_color": "FFFFFFFF"},
             {"id": "3", "tray_type": "", "tray_color": "00000000"}]},
             {"id": "128", "humidity": "4", "tray": [{"id": "0", "tray_type": "PETG", "tray_color": "00FF00FF"}]}],
             "ams_exist_bits": "11", "tray_exist_bits": "1000d", "tray_now": "255"},
         "vt_tray": {"id": "254", "tray_type": "TPU", "tray_color": "00000000"}}
job, resumed, stop, watched = None, threading.Event(), threading.Event(), threading.Event()

try:
    client = mqtt.Client(mqtt.CallbackAPIVersion.VERSION1, client_id="printer")
except AttributeError:
    client = mqtt.Client(client_id="printer")


def report(what):
    client.publish(f"device/{SERIAL}/report", json.dumps({"print": what}))


def change(**what):
    """As the P1 does: only what has changed."""
    STATE.update(what)
    report({"command": "push_status", "msg": 1, **what})


def go(asked):
    path = FILES + "/" + re.fullmatch(r"(?:ftp:///|file:///sdcard/)([\w.-]+)", asked["url"])[1]
    change(gcode_state="PREPARE", subtask_name=asked["subtask_name"], mc_percent=0, print_error=0)
    with zipfile.ZipFile(path) as z:
        gcode = z.read(asked["param"])
        assert z.testzip() is None
    used = {int(n) for n in re.findall(rb"^T(\d\d?)$", gcode, re.M)}
    # As the newer ones do, by the second list. The first has to say the same.
    places = [(p["ams_id"], p["slot_id"]) for p in asked["ams_mapping2"]]
    called = [a if a >= 128 else 4 * a + s for a, s in places]
    if asked["use_ams"] and (any(places[n] == (255, 255) for n in used)
                             or asked["ams_mapping"] != [-1 if at == 255 or s == 255 else at
                                                         for at, (_, s) in zip(called, places)]):
        return change(gcode_state="PAUSE", print_error=0x07008012)
    holder = None
    change(gcode_state="RUNNING", nozzle_target_temper=220, bed_target_temper=65)
    read = 0
    for line in gcode.splitlines(True):
        read += len(line)
        if (found := re.fullmatch(rb"T(\d\d?)\n", line)) and asked["use_ams"]:
            # As all of them do: only what is new of it.
            at = called[int(found[1])]
            if holder not in (None, at == 255):
                # Somebody pulls out what is in the way or puts in what is on the holder. Then
                # it wants to know whether that comes out.
                change(gcode_state="PAUSE", print_error=0x07FF8006 if at == 255 else 0x07FF8003)
                time.sleep(1.5)
                if at == 255:
                    watched.clear()
                    change(print_error=0x07FF8007)
                    watched.wait()
                change(gcode_state="RUNNING", print_error=0)
            holder = at == 255
            report({"command": "push_status", "ams": {"tray_now": str({255: 254, 128: 16}.get(at, at))}})
        if line.startswith(b";LAYER:"):
            time.sleep(0.08)
            change(layer_num=int(line[7:]) + 1, mc_percent=100 * read // len(gcode), mc_remaining_time=3,
                   nozzle_temper=219.8, bed_temper=64.9)
        while line.startswith(b";WAIT") and not (resumed.is_set() or stop.is_set()):
            time.sleep(0.05)
        if line.startswith(b";BREAK"):
            return change(gcode_state="FAILED", print_error=0x0300800B)
        if stop.is_set():
            return change(gcode_state="FAILED", print_error=0x0300400C)
    with open(PRINTED, "wb") as out:
        out.write(gcode)
    with open(PRINTED + ".json", "w") as out:
        json.dump(asked, out)
    change(gcode_state="FINISH", mc_percent=100, nozzle_target_temper=0, bed_target_temper=0)


def heard(_client, _user, message):
    global job
    said = json.loads(message.payload)
    if said.get("pushing", {}).get("command") == "pushall":
        return report({"command": "push_status", "msg": 0, **STATE})
    asked = said.get("print", {})
    command = asked["command"]
    if asked.get("subtask_name") == "without-developer-mode":
        return report({"command": command, "result": "failed", "err_code": 84033543,
                       "reason": "mqtt message verify failed", "sequence_id": asked["sequence_id"]})
    report({**asked, "result": "success"})
    if command == "project_file":
        resumed.clear()
        stop.clear()
        job = threading.Thread(target=go, args=(asked,), daemon=True)
        job.start()
    elif command == "pause":
        change(gcode_state="PAUSE")
    elif command == "resume":
        change(gcode_state="RUNNING")
        resumed.set()
    elif command == "ams_control":
        assert asked["param"] == "done"
        watched.set()
    elif command == "stop":
        stop.set()
    elif command == "print_speed":
        change(spd_lvl=int(asked["param"]), spd_mag=[50, 100, 124, 166][int(asked["param"]) - 1])
    elif command == "gcode_line":
        code, to = re.fullmatch(r"(M104|M140) S(\d+)\n", asked["param"]).groups()
        change(**{{"M104": "nozzle_target_temper", "M140": "bed_target_temper"}[code]: int(to)})


client.username_pw_set("bblp", CODE)
client.on_message = heard
client.on_connect = lambda *_: client.subscribe(f"device/{SERIAL}/request")
client.connect(HOST, int(PORT))
client.loop_forever()
