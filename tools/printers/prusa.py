#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Stands in for one of Prusa's printers: it connects to the server that its settings name, says
how it stands and does as it is told. Written after what the printers' firmware does, `src/connect`
in https://github.com/prusa3d/Prusa-Firmware-Buddy (9.2.0): the order of things, the names and
the reasons are from there.

    prusa.py <folder with prusa_printer_settings.ini and connect.der> <printed> [tools]

`;WAIT` and `;BREAK` in a file do the same as in klippy.py. With more than one tool it says so.
It writes down which tool prints which of the file's into `<printed>.json`.
"""
import base64
import configparser
import hashlib
import json
import os
import re
import select
import socket
import ssl
import struct
import sys
import threading
import time

FOLDER, PRINTED = sys.argv[1:3]
TOOLS = int(sys.argv[3]) if len(sys.argv) > 3 else 1
SEGMENT, TAIL, SECTOR = 512 * 512, 75000, 512
files, lock = {}, threading.RLock()
at = {"state": "IDLE", "job": None, "progress": 0, "speed": 100, "nozzle": 0, "bed": 0, "file": "", "tool": 0}
jobs, ended, transfer = 0, {}, None
go, stop, link, broken = threading.Event(), threading.Event(), None, threading.Event()


class Link:
    """The WebSocket, as the firmware has it."""

    def __init__(self, sock):
        self.sock, self.changed, self.sent = sock, time.time(), None

    def exact(self, count):
        out = b""
        while len(out) < count:
            # Another thread writes meanwhile, and OpenSSL wants that and this one after the other.
            with lock:
                waits = not self.sock.pending()
            if waits and not select.select([self.sock], [], [], 60)[0]:
                raise ConnectionError("silent")
            with lock:
                self.sock.settimeout(0)
                try:
                    more = self.sock.recv(count - len(out))
                except ssl.SSLWantReadError:
                    continue
                finally:
                    self.sock.settimeout(60)
            if not more:
                raise ConnectionError("closed")
            out += more
        return out

    def send(self, kind, body, last=True):
        head = bytes([(0x80 if last else 0) | kind])
        head += bytes([0x80 | len(body)]) if len(body) < 126 else bytes([0x80 | 126]) + struct.pack(">H", len(body))
        mask = os.urandom(4)
        with lock:
            self.sock.sendall(head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(body)))

    def say(self, what):
        """In pieces of as much as its buffer holds."""
        text = json.dumps(what).encode()
        with lock:
            for start in range(0, len(text), 512):
                self.send(1 if start == 0 else 0, text[start:start + 512], start + 512 >= len(text))


def has_job():
    return at["state"] in ("PRINTING", "PAUSED") and at["job"] is not None


def event(kind, command=None, data=None, **more):
    out = {**({"job_id": at["job"]} if has_job() and kind not in ("ACCEPTED", "REJECTED") else {}), **more}
    if data is not None:
        out["data"] = data
    if command is not None:
        out["command_id"] = command
    if link:
        try:
            link.say({**out, "state": at["state"], "event": kind})
        except OSError:
            pass


def telemetry(full=True):
    out = {}
    if transfer:
        out.update(transfer_id=transfer["id"], transfer_transferred=transfer["got"], transfer_progress=1.0)
    if has_job():
        out.update(job_id=at["job"], time_printing=5, time_remaining=180, progress=at["progress"])
    if full:
        tools = {str(i): {"type": "FFF_PRINT_HEAD", "active": i == at["tool"], "nozzle_temp": 24.5 if i == at["tool"] else 23.0, "nozzle_target_temp": at["nozzle"] or None if i == at["tool"] else None, "consumed_weight": None} if i < 8 else None for i in range(TOOLS)}
        out.update(temp_bed=23.1, target_bed=at["bed"], speed=at["speed"], flow=100, axis_z=1.0, chamber={"temp": 25.0, "target_temp": 0}, tools=tools)
    if link:
        link.say({**out, "state": at["state"]})


def become(state, **data):
    at["state"] = state
    event("STATE_CHANGED", data=data)


def job_info(command, job):
    if has_job() and job in (None, at["job"]):
        name = at["file"].rsplit("/", 1)[1]
        # As such a stick has it: the path in capitals and cut short.
        short = f"/usb/{name.upper().split('.')[0][:6]}~1.GCO"
        event("JOB_INFO", command, {"state": at["state"], "size": 1, "display_name": name, "path": short})
    elif job in ended:
        event("JOB_INFO", command, {"state": ended[job]})
    else:
        event("REJECTED", command, reason="Job ID doesn't match" if has_job() else "No job in progress")


def work(gcode, mapping):
    """It prints."""
    total, seen = len(gcode), 0
    at.update(nozzle=220, bed=65)
    turn = lambda tool: at.update(tool=(mapping or {}).get(str(tool + 1), [tool + 1])[0] - 1) if TOOLS > 1 else None
    for line in gcode.splitlines(True):
        seen += len(line)
        if found := re.fullmatch(rb"T(\d\d?)\s*", line):
            turn(int(found[1]))
            telemetry()
        if line.startswith(b";LAYER:"):
            time.sleep(0.08)
            at["progress"] = 100 * seen // total
            telemetry()
        while line.startswith(b";WAIT") and not (go.is_set() or stop.is_set()):
            time.sleep(0.05)
        if line.startswith(b";BREAK"):
            return become("ERROR", code="17201", title="HEATBED PREHEAT ERROR", text="Check the heatbed heater & thermistor wiring.")
        if stop.is_set():
            ended[at["job"]] = "FIN_STOPPED"
            at.update(nozzle=0, bed=0)
            return become("STOPPED")
    with open(PRINTED, "wb") as out:
        out.write(gcode)
    with open(PRINTED + ".json", "w") as out:
        json.dump({"tool_mapping": mapping}, out)
    ended[at["job"]] = "FIN_OK"
    at.update(nozzle=0, bed=0)
    become("FINISHED")
    # Somebody takes it away at once.
    if b";QUICK" in gcode:
        at["state"] = "IDLE"
        telemetry()


def ask():
    """For the next of a file: its end first, and then what comes before that."""
    t = transfer
    fresh = t["asked"] is None
    if fresh:
        t["file"] = int.from_bytes(os.urandom(4), "big")
    start, end = t["next"], min(t["next"] + SEGMENT, t["to"]) - 1
    t["asked"] = end
    more = {"hash": t["hash"], "team_id": t["team"], "transfer_id": t["id"]} if fresh else {}
    link.say({"transfer": "inline", **more, "chunk": 4096, "file_id": t["file"], "start": start, "end": end})


def piece(number, data):
    global transfer
    t = transfer
    if not t or number != t["file"]:
        return
    assert t["next"] + len(data) <= t["to"], "more than it wanted"
    files_at = t["data"]
    files_at[t["next"]:t["next"] + len(data)] = data
    t["next"] += len(data)
    t["got"] += len(data)
    if t["next"] <= t["asked"]:
        return
    if t["next"] < t["to"]:
        return ask()
    if t["tail"]:
        t.update(next=0, to=t["tail"], tail=0, asked=None)
        return ask()
    files[t["path"]], done = bytes(files_at), t["id"]
    transfer = None
    event("TRANSFER_FINISHED", transfer_id=done, data={"start_cmd_id": t["command"]})
    event("FILE_INFO", data={"display_name": t["path"].rsplit("/", 1)[1], "preview": "A" * 60000, "path": t["path"]})


def holds(tool):
    """What is in it, as `render.cpp` says it: orange PLA, nothing, PETG of whatever colour, one without a name, and white PLA."""
    pla = lambda colour: {"abbreviation": "PLA", "primary_color": {"color_rgba": colour}}
    what = {0: pla("#ff8000"), 2: {"abbreviation": "PETG"}, 3: {}, 4: pla("#ffffff")}.get(tool if TOOLS > 1 else 4)
    return what if what is None else {"class": "FFF", "package": {"class": "FFF", "material": {"class": "FFF", **what, "tags": []}}}


def told(command, body):
    global jobs, transfer
    said = json.loads(body)
    what, more = said["command"], said.get("kwargs", {})
    path = more.get("path", "")
    no = lambda why, **rest: event("REJECTED", command, reason=why, **rest)
    if what == "SEND_INFO":
        event("INFO", command, {"firmware": "9.2.0", "printer_type": "8.10.0" if TOOLS > 1 else "8.1.0", "sn": "CZPX1234X009XC12345", "storages": [{"mountpoint": "/usb", "type": "USB", "read_only": False, "free_space": 10**9, "is_sfn": True}], "tools": {str(i): {"type": "FFF_PRINT_HEAD", "features": {"nozzle_diameter": 0.4}, "material_package_instance": holds(i)} for i in range(TOOLS)}})
    elif what == "SEND_JOB_INFO":
        job_info(command, more["job_id"])
    elif what == "START_INLINE_DOWNLOAD":
        size = more["orig_size"]
        if transfer:
            return no("Another transfer in progress", machine_reason="TRANSFER_IN_PROGRESS")
        if path in files:
            return no("File already exists", machine_reason="FILE_EXISTS")
        # G-code begins with its end, from the start of a sector on.
        tail = max(0, size - TAIL) // SECTOR * SECTOR
        transfer = {"id": 100 + command % 1000, "path": path, "data": bytearray(size), "next": tail, "to": size, "tail": tail, "got": 0, "asked": None, "team": more["team_id"], "hash": more["hash"], "command": command}
        event("TRANSFER_INFO", command, {"size": size, "start_cmd_id": command, "type": "FROM_CONNECT"}, transfer_id=transfer["id"])
        ask()
    elif what == "STOP_TRANSFER":
        if not transfer:
            return no("No transfer in progress")
        event("FINISHED", command)
        gone, transfer = transfer["id"], None
        event("TRANSFER_STOPPED", transfer_id=gone)
    elif what == "DELETE_FILE":
        if path not in files:
            return no("File not found")
        del files[path]
        event("FILE_CHANGED", command, {"old_path": path, "file": {"type": "PRINT_FILE"}})
    elif what == "START_PRINT":
        if path not in files:
            return no("File not found")
        if at["state"] not in ("IDLE", "READY", "FINISHED", "STOPPED"):
            return no("Can't print now")
        if "tool_mapping" in more and TOOLS == 1:
            return no("MMU not enabled, can't use tools mapping")
        jobs += 1
        go.clear()
        stop.clear()
        at.update(state="PRINTING", job=jobs, progress=0, file=path)
        job_info(command, None)
        threading.Thread(target=work, args=(files[path], more.get("tool_mapping")), daemon=True).start()
    elif what == "PAUSE_PRINT":
        if at["state"] != "PRINTING":
            return no("No print to pause")
        event("FINISHED", command)
        become("PAUSED")
    elif what == "RESUME_PRINT":
        if at["state"] != "PAUSED":
            return no("No paused print to resume")
        event("FINISHED", command)
        become("PRINTING")
        go.set()
    elif what == "STOP_PRINT":
        if not has_job():
            return no("No print to stop")
        event("FINISHED", command)
        stop.set()
    elif what == "RESET_PRINTER":
        at.update(state="IDLE", job=None)
        broken.set()
    else:
        no("Unknown command")


def gcode(command, line):
    event("ACCEPTED", command)
    code, value = line.split(" S")
    at[{"M104": "nozzle", "M140": "bed", "M220": "speed"}[code]] = int(value)
    event("FINISHED", command)
    telemetry()


def session():
    global link, transfer
    settings = configparser.ConfigParser()
    settings.read(os.path.join(FOLDER, "prusa_printer_settings.ini"))
    here = settings["service::connect"]
    assert here["tls"] == "1" and here["custom_cert"] == "1" and len(here["token"]) <= 20 and len(here["hostname"]) <= 35
    with open(os.path.join(FOLDER, "connect.der"), "rb") as f:
        der = f.read()
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.check_hostname = False
    context.minimum_version = context.maximum_version = ssl.TLSVersion.TLSv1_2
    context.set_ciphers("ECDHE-ECDSA-CHACHA20-POLY1305")
    context.load_verify_locations(cadata=der)
    raw = socket.create_connection((here["hostname"], int(here["port"])), 5)
    sock = context.wrap_socket(raw)
    # It looks for the name itself: in the certificate it has to be what the settings say.
    name = dict(pair[0] for pair in sock.getpeercert()["subject"])["commonName"]
    assert name == here["hostname"], name
    sock.settimeout(60)
    key = base64.b64encode(os.urandom(16)).decode()
    sock.sendall(f"GET /p/ws HTTP/1.1\r\nHost: {here['hostname']}\r\nConnection: upgrade\r\nFingerprint: 0123456789abcdef\r\nToken: {here['token']}\r\nUpgrade: websocket\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: prusa-connect\r\n\r\n".encode())
    now = Link(sock)
    head = b""
    while not head.endswith(b"\r\n\r\n"):
        head += now.exact(1)
    proof = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
    text = head.decode()
    assert text.startswith("HTTP/1.1 101 ") and proof in text and "Connection: upgrade" in text and "Upgrade: websocket" in text and "prusa-connect" in text, text
    transfer, link = None, now
    broken.clear()
    print("connected", flush=True)

    def beats():
        while link is now:
            try:
                telemetry()
            except OSError:
                return
            time.sleep(1)

    threading.Thread(target=beats, daemon=True).start()
    while not broken.is_set():
        first, second = now.exact(2)
        assert first & 0x80 and not second & 0x80, "whole, and not masked"
        size = second & 0x7F
        if size == 126:
            size = struct.unpack(">H", now.exact(2))[0]
        body = now.exact(size)
        kind = first & 15
        if kind == 9:
            now.send(10, body)
        if kind not in (1, 2):
            continue
        command, rest = int(body[1:9], 16), body[9:]
        if body[:1] == b"T":
            piece(command, rest)
        elif body[:1] == b"J":
            assert len(rest) <= 512, "as much as it takes"
            told(command, rest)
        else:
            gcode(command, rest.decode())


while True:
    try:
        session()
    except (OSError, ConnectionError, KeyError) as e:
        print("lost", repr(e), flush=True)
    link = None
    time.sleep(0.5)
