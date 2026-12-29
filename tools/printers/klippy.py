#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Stands in for Klipper behind a real Moonraker: it answers on Klipper's socket, and what it
prints it only reads.

    klippy.py <socket> <folder with G-code> [u1|heads|changer]

It is a Snapmaker U1, or a printer without its own words for filaments: with two print heads, or
with one and a changer of three places.

A line `;WAIT` in a file holds the print there until somebody pauses or cancels it. `;BREAK`
makes the printer give the print up. What it read ends up in <folder>/../printed.
"""
import asyncio
import json
import os
import re
import sys

SOCKET, FILES = sys.argv[1], sys.argv[2]
KIND = (sys.argv[3:] or ["u1"])[0]
HEADS = {"u1": 4, "heads": 2, "changer": 1}[KIND]
PLACES = {"u1": 4, "heads": 2, "changer": 3}[KIND]
HELP = {"PAUSE": "", "RESUME": "", "CANCEL_PRINT": "", "SDCARD_PRINT_FILE": "", "M220": ""}


class Printer:
    def __init__(self):
        self.shutdown = False
        self.stats = {"state": "standby", "filename": "", "message": "", "filament_used": 0.0,
                      "total_duration": 0.0, "print_duration": 0.0,
                      "info": {"current_layer": None, "total_layer": None}}
        self.sd = {"progress": 0.0, "file_position": 0, "file_size": 0, "is_active": False,
                   "file_path": None}
        self.nozzle = {"temperature": 24.0, "target": 0.0}
        self.bed = {"temperature": 23.0, "target": 0.0}
        self.speed = 1.0
        self.job = None
        self.heads, self.used, self.head = {}, "", "extruder"
        self.clients = []

    def objects(self):
        state = "shutdown" if self.shutdown else "ready"
        message = "Shutdown due to webhooks request" if self.shutdown else "Printer is ready"
        return {
            "webhooks": {"state": state, "state_message": message},
            "print_stats": self.stats, "virtual_sdcard": self.sd,
            **{f"extruder{i or ''}": self.nozzle for i in range(HEADS)}, "heater_bed": self.bed,
            **{f"gcode_macro T{i}": {} for i in range(PLACES)}, "gcode_macro START_PRINT": {},
            "gcode_move": {"speed_factor": self.speed}, "toolhead": {"extruder": self.head},
            # As the U1 has it: red, nothing, blue, and something that it does not know.
            **({"print_task_config": {"filament_exist": [True, False, True, True],
                                      "filament_type": ["PLA", "NONE", "PLA", "NONE"],
                                      "filament_color_rgba": ["FF0000FF", "FFFFFFFF", "0000FFFF", "FFFFFFFF"]}} if KIND == "u1" else {}),
            "pause_resume": {"is_paused": self.stats["state"] == "paused"},
            "display_status": {"progress": self.sd["progress"], "message": None},
            "configfile": {"config": {}, "settings": {}}, "heaters": {"available_sensors": []},
        }

    def query(self, wanted):
        have = self.objects()
        return {name: {k: v for k, v in have[name].items() if not keys or k in keys}
                for name, keys in wanted.items() if name in have}

    async def go(self, name):
        path = os.path.join(FILES, name)
        size = os.path.getsize(path)
        self.stats.update(state="printing", filename=name, message="", filament_used=0.0)
        self.sd.update(file_size=size, file_position=0, progress=0.0, is_active=True, file_path=path)
        self.nozzle["target"], self.bed["target"] = 210.0, 60.0
        read = b""
        with open(path, "rb") as file:
            for line in file:
                read += line
                if found := re.fullmatch(rb"T(\d\d?)\n", line):
                    head = self.heads.get(int(found[1]), int(found[1]))
                    if head >= PLACES:
                        return self.over("error", f"Unknown command: T{head}")
                    if HEADS > 1:
                        self.head = f"extruder{head or ''}"
                self.sd.update(file_position=len(read), progress=len(read) / size)
                if line.startswith(b";LAYER:"):
                    self.stats["info"]["current_layer"] = int(line[7:]) + 1
                    self.nozzle["temperature"], self.bed["temperature"] = 209.5, 60.1
                    await asyncio.sleep(0.08)
                while line.startswith(b";WAIT") and not self.resumed:
                    await asyncio.sleep(0.05)
                if line.startswith(b";BREAK"):
                    return self.over("error", "Extrude below minimum temp")
                self.stats["filament_used"] = 1000.0 * len(read) / size
        with open(os.path.join(FILES, "..", "printed"), "wb") as out:
            out.write(read)
        with open(os.path.join(FILES, "..", "heads.json"), "w") as out:
            json.dump({**self.heads, "used": self.used}, out)
        self.over("complete")

    def over(self, state, message=""):
        if self.job:
            job, self.job = self.job, None
            if job is not asyncio.current_task():
                job.cancel()
        self.stats.update(state=state, message=message)
        self.sd["is_active"] = False
        self.nozzle["target"] = self.bed["target"] = 0.0

    def off(self):
        if self.job:
            self.over("error", "Klipper state: Shutdown")
        self.shutdown = True
        self.tell("notify_klippy_shutdown")

    def script(self, text):
        for line in text.splitlines():
            line = line.strip()
            if line in ("RESTART", "FIRMWARE_RESTART"):
                # Klipper hangs up and begins anew.
                for writer in self.clients:
                    writer.close()
                self.__init__()
                return
            if self.shutdown:
                raise ValueError("Printer is not ready")
            if found := re.match(r'SDCARD_PRINT_FILE FILENAME="?(.+?)"?$', line):
                if self.job:
                    raise ValueError("SD busy")
                self.resumed = False
                self.job = asyncio.get_running_loop().create_task(self.go(found[1].strip("/")))
            elif found := re.match(r"SET_HEATER_TEMPERATURE HEATER=(\S+) TARGET=(\S+)$", line):
                (self.bed if found[1] == "heater_bed" else self.nozzle)["target"] = float(found[2])
            elif found := re.match(r"M220 S(\d+)$", line):
                self.speed = int(found[1]) / 100
            elif found := re.match(r"SET_PRINT_EXTRUDER_MAP CONFIG_EXTRUDER=(\d+) MAP_EXTRUDER=([0-3])$", line):
                self.heads[int(found[1])] = int(found[2])
            elif found := re.match(r"SET_PRINT_USED_EXTRUDERS EXTRUDERS=([0-3](?:,[0-3])*)$", line):
                self.used = found[1]
            elif line == "M112":
                self.off()
            elif line.startswith("PAUSE") and self.job:
                self.stats["state"] = "paused"
            elif line.startswith("RESUME") and self.job:
                self.stats["state"], self.resumed = "printing", True
            elif line.startswith("CANCEL_PRINT"):
                self.over("cancelled")

    def ask(self, method, params):
        if method == "info":
            state = "shutdown" if self.shutdown else "ready"
            return {"state": state, "state_message": "Printer is " + state, "hostname": "printer",
                    "klipper_path": "/k", "python_path": "/p", "process_id": os.getpid(), "user_id": 0,
                    "group_id": 0, "log_file": "/tmp/klippy.log", "config_file": "/tmp/printer.cfg",
                    "software_version": "v0.12", "cpu_info": "", "app": "Klipper"}
        if method == "list_endpoints":
            return {"endpoints": ["info", "emergency_stop", "register_remote_method", "objects/list",
                                  "objects/query", "objects/subscribe", "gcode/help", "gcode/script",
                                  "gcode/restart", "gcode/firmware_restart", "gcode/subscribe_output",
                                  "pause_resume/pause", "pause_resume/resume", "pause_resume/cancel",
                                  "query_endstops/status"]}
        if method == "objects/list":
            return {"objects": list(self.objects())}
        if method in ("objects/query", "objects/subscribe"):
            return {"eventtime": asyncio.get_running_loop().time(), "status": self.query(params["objects"])}
        if method == "gcode/help":
            return HELP
        if method == "gcode/script":
            self.script(params["script"])
        elif method.startswith("pause_resume/"):
            self.script({"pause": "PAUSE", "resume": "RESUME", "cancel": "CANCEL_PRINT"}[method.split("/")[1]])
        elif method == "emergency_stop":
            self.off()
        elif method.endswith("restart"):
            self.script("RESTART")
        return {}

    def tell(self, method):
        for writer in self.clients:
            writer.write(json.dumps({"method": method, "params": {}}).encode() + b"\x03")

    async def serve(self, reader, writer):
        self.clients.append(writer)
        template = {}
        async def push():
            while True:
                await asyncio.sleep(0.25)
                if template:
                    params = {"eventtime": 0.0, "status": self.query(template["wanted"])}
                    writer.write(json.dumps({**template["as"], "params": params}).encode() + b"\x03")
        pushing = asyncio.create_task(push())
        try:
            while True:
                request = json.loads((await reader.readuntil(b"\x03"))[:-1])
                method, params = request["method"], request.get("params", {})
                try:
                    answer = {"result": self.ask(method, params)}
                    if method == "objects/subscribe":
                        template = {"as": params.get("response_template", {}), "wanted": params["objects"]}
                except (ValueError, KeyError) as wrong:
                    answer = {"error": {"error": "WebRequestError", "message": str(wrong)}}
                if "id" in request:
                    writer.write(json.dumps({"id": request["id"], **answer}).encode() + b"\x03")
        except asyncio.IncompleteReadError:
            pushing.cancel()
            self.clients.remove(writer) if writer in self.clients else None


async def main():
    if os.path.exists(SOCKET):
        os.remove(SOCKET)
    server = await asyncio.start_unix_server(Printer().serve, SOCKET, limit=1 << 20)
    async with server:
        await server.serve_forever()


asyncio.run(main())
