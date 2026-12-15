#!/usr/bin/env python3
"""A stand-in for hyprseatd that answers the API with a lab of made-up seats, for looking at the app
without a daemon, seats or hardware: `fake_hyprseatd.py <socket>`, then run hyprseat-app with
HYPRSEAT_SOCKET=<socket>. The caller is an admin. Stopping, moving, switching setups, starting and
ejecting change what it reports, and watchers hear of it; nothing real is touched."""
import copy
import getpass
import json
import os
import socket
import sys
import threading
import time

# HYPRSEAT_SHOT_AS: answer as if that user asked (a seat's user, for `hyprseat-app --panel`)
ADMIN = getpass.getuser()
ME = os.environ.get("HYPRSEAT_SHOT_AS") or ADMIN


def out(name, maker="", model="", mode="1920x1080", seat=None, connected=True, enabled=True):
    return {"name": name, "card": "card1", "connected": connected, "enabled": enabled, "maker": maker,
            "model": model, "mode": mode if connected else None, "seat": seat}


def dev(id, name, seat=None, removable="removable", hub=False, selectable=True, shared=()):
    return {"id": id, "name": name, "removable": removable, "selectable": selectable, "hub": hub, "seat": seat,
            "shared": list(shared)}


def seat(name, user, outputs, devices, state="running"):
    return {"seat": name, "user": user or "-", "outputs": outputs, "devices": devices, "state": state, "pid": 4242}


STATE = {
    "seats": [
        seat("tv", "giulia", ["HDMI-A-1"], ["3-2:046d:c52b", "3-3:054c:0ce6"]),
        seat("study", "marco", ["DP-2", "DP-6"], ["5-1:1532:0098", "5-2:04d9:a0f8"]),
        seat("kids", None, ["DP-3"], ["6-1:05e3:0610"], state="greeter"),
        seat("guest", "sara", ["HDMI-A-2"], ["7-1:046d:c534", "7-2:413c:2113"]),
        seat("lab", "luca", ["DP-4"], ["8-1:045e:07a5", "8-2:046d:c077"], state="waiting"),
    ],
    "outputs": [
        out("DP-1", "DEL", "DELL U2723QE", "3840x2160"),
        out("HDMI-A-1", "SAM", "QE55Q80C", "3840x2160", seat="tv"),
        out("DP-2", "GSM", "27GP850", "2560x1440", seat="study"),
        out("DP-6", "GSM", "24MP400", seat="study", connected=False, enabled=False),
        out("DP-3", "AUS", "VG249Q", seat="kids"),
        out("HDMI-A-2", "PHL", "243V7", seat="guest"),
        out("DP-4", "", "", seat="lab", connected=False, enabled=False),
        out("DP-5", "BNQ", "GW2480", enabled=False),
        out("HDMI-A-3", "ACR", "H6517ST", "1920x1080", enabled=False),
        out("eDP-1", "SDC", "", "2560x1600"),
    ],
    "devices": [
        dev("1-2:048d:c997", "ITE Device(8910) Keyboard", removable="fixed", selectable=False),
        dev("1-3:06cb:00f9", "Synaptics touchpad", removable="fixed", selectable=False),
        dev("2-1:1532:0084", "Razer DeathAdder V2"),
        dev("2-4:046d:085e", "Logitech BRIO webcam"),
        dev("3-2:046d:c52b", "Logitech Unifying Receiver", seat="tv"),
        dev("3-3:054c:0ce6", "DualSense Wireless Controller", seat="tv"),
        dev("5-1:1532:0098", "Razer BlackWidow", seat="study"),
        dev("5-2:04d9:a0f8", "USB Gaming Mouse", seat="study"),
        dev("6-1:05e3:0610", "USB2.0 Hub", seat="kids", hub=True),
        dev("7-1:046d:c534", "Logitech USB Receiver", seat="guest"),
        dev("7-2:413c:2113", "Dell KB216 Keyboard", seat="guest"),
        dev("8-1:045e:07a5", "Microsoft Wireless Receiver", seat="lab"),
        dev("8-2:046d:c077", "Logitech M105 Mouse", seat="lab"),
        dev("4-4:0951:1666", "Kingston DataTraveler 3.0", shared=["tv", "seat0:ro"]),
        dev("9-1:1a2c:4c5e", "USB Keyboard"),
        dev("9-2:093a:2510", "Optical Mouse"),
    ],
    "media": [
        {"device": "4-4:0951:1666", "dev": "/dev/sdb1", "fstype": "vfat", "label": "ARCH_202609",
         "doors": [{"user": ME, "path": f"/run/media/{ME}/ARCH_202609", "readonly": True},
                   {"user": "giulia", "path": "/run/media/giulia/ARCH_202609", "readonly": False}]},
        {"device": "6-1:05e3:0610", "dev": "/dev/sdc1", "fstype": "exfat", "label": "PHOTOS", "doors": []},
    ],
    "audio": [
        {"output": "HDMI-A-1", "node": "alsa_output.hdmi-1", "to": "tv", "detached": False},
        {"output": "DP-2", "node": "alsa_output.hdmi-2", "to": "guest", "detached": True},
        {"output": "DP-1", "node": "alsa_output.hdmi-3", "to": "seat0", "detached": False},
    ],
    "policy": {"admins": [ADMIN], "users": ["giulia", "marco", "sara", "luca", "anna"], "greeter": "hyprseat-greeter",
               "allow_ports": []},
    "setups": [
        {"name": "Full house", "owner": ME, "starts": "login", "shares": [], "audio": [],
         "seats": [{"seat": s["seat"], "outputs": s["outputs"], "devices": s["devices"],
                    "user": None if s["user"] == "-" else s["user"]} for s in []]},
        {"name": "Evening", "owner": ME, "starts": "outputs", "shares": [], "audio": [],
         "seats": [{"seat": "tv", "outputs": ["HDMI-A-1"], "devices": ["3-2:046d:c52b"], "user": "giulia"}]},
        {"name": "Homework", "owner": ME, "starts": "manual", "shares": [], "audio": [],
         "seats": [{"seat": "study", "outputs": ["DP-2", "DP-6"], "devices": ["5-1:1532:0098", "5-2:04d9:a0f8"],
                    "user": "marco"},
                   {"seat": "kids", "outputs": ["DP-3"], "devices": ["6-1:05e3:0610"], "user": None}]},
    ],
}
STATE["setups"][0]["seats"] = [{"seat": s["seat"], "outputs": s["outputs"], "devices": s["devices"],
                                 "user": None if s["user"] == "-" else s["user"]} for s in STATE["seats"]]
LOCK = threading.Lock()
WATCHERS = []
EJECT_TRIES = {}
IDENTIFIED = [("9-1:1a2c:4c5e", "USB Keyboard", "keyboard"), ("9-2:093a:2510", "Optical Mouse", "pointer")]


def current():
    run = sorted(s["seat"] for s in STATE["seats"])
    for u in STATE["setups"]:
        if sorted(x["seat"] for x in u["seats"]) == run:
            return u["name"]
    return None


def changed(*kinds):
    for w in list(WATCHERS):
        for k in kinds:
            try:
                w.send(json.dumps({"event": k}).encode())
            except OSError:
                WATCHERS.remove(w)


def answer(req):
    op = req.get("op")
    ok = {"ok": True}
    if op == "hello":
        return {**ok, "version": 1, "daemon": "0.1.0-fake", "provider": True,
                "login_screen": STATE.get("login_screen", False)}
    if op == "login-screen":
        STATE["login_screen"] = bool(req.get("on"))
        changed("policy")
        return {**ok, "login_screen": STATE["login_screen"]}
    if op == "status":
        return {**ok, "seats": STATE["seats"]}
    if op == "outputs":
        return {**ok, "outputs": STATE["outputs"]}
    if op == "devices":
        return {**ok, "devices": STATE["devices"]}
    if op == "media":
        return {**ok, "media": STATE["media"]}
    if op == "audio":
        return {**ok, "audio": STATE["audio"]}
    if op == "policy":
        return {**ok, "policy": STATE["policy"]}
    if op == "setups":
        return {**ok, "setups": STATE["setups"], "current": current()}
    if op == "show":
        return ok
    if op == "stop":
        STATE["seats"] = [s for s in STATE["seats"] if s["seat"] != req["seat"]]
        for o in STATE["outputs"]:
            if o["seat"] == req["seat"]:
                o["seat"], o["enabled"] = None, False
        for d in STATE["devices"]:
            if d["seat"] == req["seat"]:
                d["seat"] = None
        changed("seats", "outputs", "devices")
        return ok
    if op == "assign":
        for d in STATE["devices"]:
            if d["id"] == req["device"]:
                d["seat"] = req.get("seat")
        for s in STATE["seats"]:
            s["devices"] = [x for x in s["devices"] if x != req["device"]]
            if s["seat"] == req.get("seat"):
                s["devices"].append(req["device"])
        changed("devices", "seats")
        return ok
    if op == "eject":
        n = EJECT_TRIES.get(req["device"], 0)
        EJECT_TRIES[req["device"]] = n + 1
        if n == 0 and not req.get("force"):
            return {"ok": False, "error": {"kind": "refused", "message": "open in gimp (31337): close it, or eject with force"},
                    "busy": ["gimp (31337)"]}
        for m in STATE["media"]:
            if m["device"] == req["device"]:
                m["doors"] = [d for d in m["doors"] if d["user"] != ME]
        changed("media")
        return {**ok, "unplug": []}
    if op == "identify":
        exclude = req.get("exclude", [])
        time.sleep(2.5)
        for d, name, kind in IDENTIFIED:
            if d not in exclude:
                return {**ok, "identified": {"device": d, "name": name, "kind": kind}}
        time.sleep(min(req.get("seconds", 20), 20))
        return ok
    if op == "start":
        if any(s["seat"] == req["seat"] for s in STATE["seats"]):
            return {"ok": False, "error": {"kind": "refused", "message": f"seat {req['seat']} already exists"}}
        time.sleep(1.5)
        STATE["seats"].append(seat(req["seat"], req.get("user"), req["outputs"], req["devices"],
                                   state="running" if req.get("user") else "greeter"))
        for o in STATE["outputs"]:
            if o["name"] in req["outputs"]:
                o["seat"], o["enabled"] = req["seat"], True
        for d in STATE["devices"]:
            if d["id"] in req["devices"]:
                d["seat"] = req["seat"]
        changed("seats", "outputs", "devices")
        return ok
    if op == "setup-apply":
        u = next((u for u in STATE["setups"] if u["name"] == req["name"]), None)
        if not u:
            return {"ok": False, "error": {"kind": "refused", "message": f"no setup {req['name']}"}}
        names = {x["seat"] for x in u["seats"]}
        for s in list(STATE["seats"]):
            if s["seat"] not in names:
                answer({"op": "stop", "seat": s["seat"]})
        for x in u["seats"]:
            if not any(s["seat"] == x["seat"] for s in STATE["seats"]):
                answer({"op": "start", "seat": x["seat"], "user": x["user"], "outputs": x["outputs"],
                        "devices": x["devices"]})
        changed("setups")
        return {**ok, "problems": []}
    if op in ("setup-save", "setup-delete", "share", "mount", "recover", "policy-edit"):
        if op == "setup-delete":
            STATE["setups"] = [u for u in STATE["setups"] if u["name"] != req["name"]]
            changed("setups")
        if op == "recover":
            return {**ok, "recovered": []}
        return ok
    return {"ok": False, "error": {"kind": "protocol", "message": f"unknown op {op}"}}


def serve(conn):
    try:
        while True:
            data = conn.recv(1 << 20)
            if not data:
                return
            req = json.loads(data)
            if req.get("op") == "watch":
                conn.send(json.dumps({"ok": True}).encode())
                WATCHERS.append(conn)
                return
            if req.get("op") == "identify":
                resp = answer(req)  # waits: not while holding everyone else
            else:
                with LOCK:
                    resp = answer(req)
            conn.send(json.dumps(resp).encode())
    except (OSError, ValueError):
        return


def main():
    path = sys.argv[1]
    if os.path.exists(path):
        os.unlink(path)
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    srv.bind(path)
    srv.listen(16)
    while True:
        conn, _ = srv.accept()
        threading.Thread(target=serve, args=(conn,), daemon=True).start()


if __name__ == "__main__":
    main()
