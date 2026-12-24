#!/usr/bin/env python3
"""A stand-in for hyprseatd with the household of the approved mockup (docs/design/m7-coverage.md):
four seats (tv, studio, bimbi, ospite), a laptop with a monitor, a lent screen, a hub, sticks and a
disk, three setups. For looking at the interface without a daemon, seats or hardware:
    fake_service.py <socket> <fixtures dir>
HYPRSEAT_SHOT_AS: answer as that person (default: the admin, who is whoever runs it, or
HYPRSEAT_SHOT_ADMIN). HYPRSEAT_SHOT_LANG=en: the household's names in English. HYPRSEAT_SHOT_ASKED: a
file that gets a line for each request to change something, as it came. It also writes the
bridge's fixtures (sessions, dpms, accounts, doctor, started) into <fixtures dir>, and changes them when a
seat starts or stops. Everything it is asked to do changes what it reports, and watchers hear of
it; nothing real is touched."""
import copy
import getpass
import json
import os
import re
import socket
import sys
import threading
import time

ADMIN = os.environ.get("HYPRSEAT_SHOT_ADMIN") or getpass.getuser()
ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
with open(os.path.join(ROOT, "Cargo.toml")) as f:
    VERSION = re.search(r'^version = "(.+)"$', f.read(), re.M).group(1)
ME = os.environ.get("HYPRSEAT_SHOT_AS") or ADMIN
ASKED = os.environ.get("HYPRSEAT_SHOT_ASKED")
FIX = sys.argv[2] if len(sys.argv) > 2 else None
NOW = int(time.time())


def out(name, maker, model, mode, seat=None, size=(527, 296), connected=True, enabled=True, card="card1"):
    return {"name": name, "card": card, "connected": connected, "enabled": enabled if connected else False,
            "maker": maker, "model": model, "mode": mode if connected else None, "seat": seat,
            "size_mm": list(size) if connected else None}


def dev(id, name, kinds, seat=None, removable="removable", hub=False, shared=(), present=True, selectable=True, about=None):
    d = {"id": id, "name": name, "removable": removable, "selectable": selectable, "hub": hub, "seat": seat,
         "shared": list(shared), "kinds": kinds, "present": present}
    if about:
        d["about"] = about
    return d


def seat(name, user, outputs, devices, number, state="running"):
    return {"seat": name, "user": user or "-", "outputs": outputs, "devices": devices, "state": state, "pid": 4242,
            "number": number, "colour": number}


S = {
    "outputs": [
        out("eDP-1", "SDC", "", "2560x1600", size=(344, 215)),
        out("DP-1", "DEL", "U2723QE", "3840x2160", size=(597, 336)),
        out("HDMI-A-1", "SAM", "QE55Q80C", "3840x2160", "tv", size=(1210, 680)),
        out("DP-2", "GSM", "27GL850", "2560x1440", "studio", size=(597, 336)),
        out("DP-3", "AOC", "24G2", "1920x1080", "bimbi"),
        out("HDMI-A-2", "SEC", "EH-TW740", "1920x1080", "ospite", size=(0, 0)),
        out("DP-4", "BNQ", "GW2480", "1920x1080", enabled=False),
        # on the other graphics card (a laptop's USB-C wired to its integrated GPU)
        out("DP-7", "LEN", "L24q-35", "2560x1440", enabled=False, card="card0"),
        out("DP-5", "", "", None, connected=False),
        out("DP-6", "", "", None, connected=False),
        out("HDMI-A-3", "", "", None, connected=False),
    ],
    "devices": [
        dev("1-8:048d:c997", "ITE Device(8910) Keyboard", ["keyboard"], removable="fixed", selectable=False),
        dev("1-9:06cb:00f9", "Synaptics TM3562-003", ["touchpad"], removable="fixed", selectable=False),
        dev("3-9:05ac:12a8", "iPhone", ["other"],
            about={"charging": "fast", "speed": 480, "power": 500, "can": ["apple", "photos"], "chip": "A16"}),
        dev("3-1:046d:b034", "Logitech MX Master 3S", ["pointer"],
            about={"battery": 55, "charging": "no", "speed": 12, "power": 98}),
        # an iPhone: what the kernel tells (the bridge asks the rest of the fake usbmuxd)
        dev("3-8:05ac:12a8", "iPhone", ["other"],
            about={"charging": "slow", "speed": 480, "power": 500, "can": ["apple", "network", "photos"], "chip": "A17 Pro"}),
        dev("1-7:0408:5473", "Integrated Camera", ["webcam"], removable="fixed"),
        dev("3-3:b58e:9e84", "Blue Yeti", ["audio"], shared=["seat0", "tv"]),
        dev("1-4:05e3:0610", "Hub USB a 4 porte", ["hub"], seat="tv", hub=True),
        dev("1-4.1:046d:b342", "Logitech K380", ["keyboard"], seat="tv"),
        dev("1-4.2:1532:0083", "Razer Basilisk X", ["pointer"], seat="tv"),
        dev("1-4.3:054c:0ce6", "DualSense", ["controller", "audio"], seat="tv",
            about={"battery": 80, "charging": "charging", "speed": 12, "power": 500}),
        dev("1-4.4:0781:5581", "SanDisk Ultra", ["storage"], seat="tv"),
        dev("2-3:05ac:024f", "Keychron K2", ["keyboard"], seat="studio"),
        dev("2-4:046d:c53f", "Logitech G305", ["pointer"], seat="studio"),
        # encrypted, nobody unlocked it yet
        dev("2-5:0781:5583", "SanDisk Cruzer", ["storage"], seat="studio"),
        # nothing on it opens: new, or a filesystem Hyprseat does not know
        dev("3-3:18a5:0302", "Verbatim Store 'n' Go", ["storage"], seat="ospite"),
        dev("2-1:046d:c534", "Logitech MK270", ["keyboard", "pointer"], seat="bimbi"),
        dev("3-2:1997:2433", "Rii mini K12", ["keyboard", "touchpad"], seat="ospite"),
        dev("1-2:045e:0b12", "Controller Xbox", ["controller"], seat="tv", present=False),
        dev("3-4:0b0e:24b4", "Jabra Evolve2 30", ["audio"]),
        dev("2-2", "Logitech Unifying", ["port", "keyboard"], seat="bimbi", present=False),
        dev("3-5:1058:25a2", "WD Elements", ["storage"], shared=["seat0", "studio:ro"]),
        dev("3-6:0951:1666", "Kingston DataTraveler", ["storage"]),
        # on the main seat, not mounted by Hyprseat: the desktop opens it
        dev("3-7:090c:1000", "Samsung Flash Drive", ["storage"]),
        dev("4-1:1a2c:4c5e", "USB Keyboard", ["keyboard"]),
        dev("4-2:093a:2510", "Optical Mouse", ["pointer"]),
        # a USB 3 hub: two hubs to the kernel, on the two ports of one connector
        dict(dev("4-3:2109:2815", "USB2.0 Hub", ["hub"], hub=True, about={"speed": 480}), peer="5-3:2109:0815"),
        dict(dev("5-3:2109:0815", "USB3.0 Hub", ["hub"], hub=True, about={"speed": 5000}), peer="4-3:2109:2815"),
        dev("4-3.4:1532:0098", "Razer DeathAdder Essential", ["pointer"], about={"speed": 12, "power": 500}),
        dev("5-3.2:0951:1666", "DataTraveler 3.0", ["storage"], about={"speed": 5000, "power": 144}),
    ],
    "seats": [
        seat("tv", "giulia", ["HDMI-A-1"], ["1-4", "1-2:045e:0b12"], 2),
        seat("studio", "marco", ["DP-2"], ["2-3:05ac:024f", "2-4:046d:c53f", "2-5:0781:5583"], 3),
        seat("bimbi", None, ["DP-3"], ["2-1:046d:c534", "2-2"], 4, state="greeter"),
        seat("ospite", "sara", ["HDMI-A-2"], ["3-2:1997:2433", "3-3:18a5:0302"], 5),
    ],
    "media": [
        {"device": "1-4.4:0781:5581", "dev": "/dev/sdb1", "fstype": "vfat", "label": "SANDISK", "size": 32_000_000_000,
         "used": 12_160_000_000, "ejected": [],
         "doors": [{"user": "giulia", "path": "/run/media/giulia/SANDISK", "readonly": False}]},
        {"device": "3-5:1058:25a2", "dev": "/dev/sdc1", "fstype": "exfat", "label": "WD", "size": 1_000_000_000_000,
         "used": 710_000_000_000, "ejected": [],
         "doors": [{"user": ADMIN, "path": f"/run/media/{ADMIN}/WD", "readonly": False},
                   {"user": "marco", "path": "/run/media/marco/WD", "readonly": True}]},
        {"device": "3-6:0951:1666", "dev": "/dev/sdd1", "fstype": "vfat", "label": "KINGSTON", "size": 16_000_000_000,
         "used": 1_920_000_000, "ejected": [ADMIN], "doors": []},
        {"device": "2-5:0781:5583", "dev": "/dev/sde1", "fstype": "crypto_LUKS", "label": "", "size": 64_000_000_000,
         "ejected": [], "doors": [], "locked": True},
    ],
    # files open on a drive, by whose door: what a refused eject answers
    "open": {("1-4.4:0781:5581", "giulia"): [{"program": "libreoffice", "pid": 4711, "path": "tesi.odt"},
                                             {"program": "gimp", "pid": 4712, "path": "foto-23.jpg"}],
             ("3-5:1058:25a2", "marco"): [{"program": "vlc", "pid": 5100, "path": "film/serata.mkv"}]},
    "audio": [
        {"output": "HDMI-A-1", "node": "alsa_output.pci-0000_01_00.1.hdmi-stereo", "to": "tv", "detached": False},
        {"output": "DP-3", "node": "alsa_output.pci-0000_01_00.1.hdmi-stereo-extra1", "to": "seat0", "detached": True},
        {"output": "HDMI-A-2", "node": "alsa_output.pci-0000_01_00.1.hdmi-stereo-extra2", "to": "ospite", "detached": False},
        {"output": "DP-4", "node": "alsa_output.pci-0000_01_00.1.hdmi-stereo-extra3", "to": "seat0", "detached": False},
    ],
    "policy": {"admins": [ADMIN], "users": ["giulia", "marco", "sara", "leo"], "lenders": [ADMIN],
               "greeter": "hyprseat-greeter", "allow_ports": []},
    "setups": [
        {"name": "Serata", "owner": ADMIN, "starts": "outputs",
         "seats": [{"seat": "tv", "outputs": ["HDMI-A-1"], "devices": ["1-4", "1-2:045e:0b12"], "user": "giulia"},
                   {"seat": "studio", "outputs": ["DP-2"], "devices": ["2-3:05ac:024f", "2-4:046d:c53f"], "user": "marco"},
                   {"seat": "bimbi", "outputs": ["DP-3"], "devices": ["2-1:046d:c534"], "user": None},
                   {"seat": "ospite", "outputs": ["HDMI-A-2"], "devices": ["3-2:1997:2433"], "user": "sara"}],
         "shares": [{"device": "3-5:1058:25a2", "with": ["seat0", "studio:ro"]}],
         "audio": [{"output": "HDMI-A-1", "to": "tv"}]},
        {"name": "Casa piena", "owner": ADMIN, "starts": "login",
         "seats": [{"seat": "tv", "outputs": ["HDMI-A-1"], "devices": ["1-4"], "user": "giulia"},
                   {"seat": "studio", "outputs": ["DP-2"], "devices": ["2-3:05ac:024f", "2-4:046d:c53f"], "user": None},
                   {"seat": "bimbi", "outputs": ["DP-3"], "devices": ["2-1:046d:c534"], "user": None},
                   {"seat": "ospite", "outputs": ["HDMI-A-2"], "devices": ["3-2:1997:2433"], "user": "sara"},
                   {"seat": "lab", "outputs": ["DP-4"], "devices": ["4-1:1a2c:4c5e", "4-2:093a:2510"], "user": "leo"}],
         "shares": [{"device": "3-5:1058:25a2", "with": ["studio:ro", "tv"]}],
         "audio": [{"output": "HDMI-A-1", "to": "tv"}, {"output": "HDMI-A-2", "to": "ospite"}]},
        {"name": "Compiti", "owner": ADMIN, "starts": "manual",
         "seats": [{"seat": "studio", "outputs": ["DP-2"], "devices": ["2-3:05ac:024f", "2-4:046d:c53f"], "user": "marco"},
                   {"seat": "bimbi", "outputs": ["DP-3"], "devices": ["2-1:046d:c534"], "user": None}],
         "shares": [], "audio": []},
    ],
    "settings": {"transition": True, "notices": True, "countdown": True},
    "notices": [],
    "login_screen": False,
}
# seat numbers given so far: they stay with the name
NUMBERS = {"tv": 2, "studio": 3, "bimbi": 4, "ospite": 5, "lab": 6}
# colours given to seats before they start
COLOURS = {}
LOCK = threading.Lock()
WATCHERS = []
NOTICE_ID = [100]
ACCOUNTS = [("giulia", "Giulia", 1001), ("marco", "Marco", 1002), ("sara", "Sara", 1003), ("leo", "Leo", 1004),
            ("anna", "Anna", 1005)]


def patches(of):
    return len(os.listdir(os.path.join(ROOT, "patches", of)))


def fixtures():
    """The bridge's view of logind, the screens' power, the accounts and the doctor."""
    if not FIX:
        return
    os.makedirs(FIX, exist_ok=True)
    sess = [{"session": "2", "uid": 1000, "user": ADMIN, "seat": "seat0", "class": "user", "since": NOW - 3 * 3600,
             "locked": False}]
    for i, s in enumerate(S["seats"]):
        if s["user"] == "-":
            sess.append({"session": f"g{i}", "uid": 950, "user": "hyprseat-greeter", "seat": f"seat-hyprseat-{s['seat']}",
                         "class": "greeter", "since": NOW - 600, "locked": False})
            continue
        uid = next((a[2] for a in ACCOUNTS if a[0] == s["user"]), 1100)
        x = {"session": f"s{i}", "uid": uid, "user": s["user"], "seat": f"seat-hyprseat-{s['seat']}", "class": "user",
             "since": NOW - 3600 - 600 * i, "locked": s["seat"] == "studio"}
        if x["locked"]:
            x["locked_since"] = NOW - 12 * 60
        sess.append(x)
    dpms = {o["name"]: ("Off" if o["name"] == "HDMI-A-2" else "On") for o in S["outputs"] if o["connected"]}
    accounts = [{"name": ADMIN, "uid": 1000, "full_name": ADMIN.capitalize(), "home": f"/home/{ADMIN}", "last_login": NOW - 3 * 3600}]
    accounts += [{"name": n, "uid": u, "full_name": f, "home": f"/home/{n}", "last_login": NOW - 86400 * (u - 1000)}
                 for n, f, u in ACCOUNTS]
    # as `hyprseat doctor --json` writes it: here with no free keyboard or mouse left
    doctor = {"checks": [
        {"id": "service", "status": "ok", "detail": f"hyprseatd {VERSION}, API 1"},
        {"id": "provider", "status": "ok", "detail": "hyprseat provide"},
        {"id": "policy", "status": "ok", "detail": "/etc/hyprseat/policy.conf"},
        {"id": "admin", "status": "ok", "detail": ADMIN},
        {"id": "seat-users", "status": "ok", "detail": "giulia, marco, sara, leo"},
        {"id": "greeter", "status": "ok", "detail": "hyprseat-greeter"},
        {"id": "login-screen", "status": "ok", "detail": "SDDM, silent"},
        {"id": "pam", "status": "ok", "detail": "hyprseat, hyprseat-login"},
        {"id": "compositor", "status": "ok", "detail": "/opt/hyprseat/bin/Hyprland"},
        {"id": "outputs", "status": "ok", "detail": "7 / 10"},
        {"id": "free-input", "status": "warn", "detail": "3-6:0951:1666 (Kingston DataTraveler)"},
        {"id": "pieces", "status": "ok", "detail": "2 shortcuts, 3 rules"},
        {"id": "panel", "status": "ok", "detail": "hyprseat-panel.service"},
    ], "versions": {"hyprseat": VERSION, "hyprland": {"release": "0.57.2", "patches": patches("hyprland"), "commit": "4f1c2e0"},
                    "aquamarine": {"release": "0.16.0", "patches": patches("aquamarine"), "commit": "9a8b7c6"},
                    "quickshell": {"release": "0.3.2"}}}
    started = {s["seat"]: NOW - 3600 - 600 * i - 60 for i, s in enumerate(S["seats"])}
    for name, v in (("sessions", sess), ("dpms", dpms), ("accounts", accounts), ("doctor", doctor),
                    ("started", started)):
        tmp = os.path.join(FIX, name + ".json.new")
        with open(tmp, "w") as f:
            json.dump(v, f)
        os.replace(tmp, os.path.join(FIX, name + ".json"))


def changed(*kinds):
    fixtures()
    for w in list(WATCHERS):
        for k in kinds:
            try:
                w.send(json.dumps({"event": k}).encode())
            except OSError:
                if w in WATCHERS:
                    WATCHERS.remove(w)


def current():
    run = sorted((s["seat"], s["user"] if s["user"] != "-" else None) for s in S["seats"])
    for u in S["setups"]:
        if sorted(x["seat"] for x in u["seats"]) == [r[0] for r in run]:
            return u["name"]
    return None


def refuse(message, **extra):
    return {"ok": False, "error": {"kind": "refused", "message": message}, **extra}


def is_admin():
    return ME in S["policy"]["admins"]


# what the service tells someone who is not an admin: their own seats as they are; of the others
# the name, number, colour and state; not the other seats' screens and devices, nor the setups
def own_seats():
    """The seats ME is signed in to; None: ME sees all."""
    return None if is_admin() else [s["seat"] for s in S["seats"] if s["user"] == ME]


def hidden(s):
    return {"seat": s["seat"], "user": "", "outputs": [], "devices": [], "state": s["state"], "pid": None,
            "number": s["number"], "colour": s["colour"], "hidden": True}


def seen_devices(devices, mine):
    ours = lambda s: s.removesuffix(":ro") in mine
    seen = []
    for d in devices:
        if d["seat"] in mine:
            seen.append(d)
        elif d["seat"] is None or any(ours(s) for s in d["shared"]):
            seen.append({**d, "shared": [s for s in d["shared"] if ours(s) or s.removesuffix(":ro") == "seat0"]})
    return seen


def notice(kind, user, **f):
    NOTICE_ID[0] += 1
    S["notices"].append({"id": NOTICE_ID[0], "kind": kind, "at": int(time.time()), "user": user, "name": "", "files": [], **f})
    changed("notices")


def stop(name):
    s = next((x for x in S["seats"] if x["seat"] == name), None)
    if not s:
        return refuse(f"no seat {name}")
    S["seats"].remove(s)
    for o in S["outputs"]:
        if o["seat"] == name:
            o["seat"], o["enabled"] = None, False
    for d in S["devices"]:
        if d["seat"] == name:
            d["seat"] = None
    changed("seats", "outputs", "devices", "setups")
    return {"ok": True}


# a seat's layout (`layout`): studio's desktop, marco signed in; his Hyprland places DP-8 itself
LAYOUTS = {
    "studio": {
        "saved": {"DP-2": {"position": "0x0"}, "HDMI-A-3": {"mode": "1920x1080@60", "position": "-1280x0", "scale": "1.5"}},
        "screens": [
            {"name": "DP-2", "description": "LG Electronics 27GL850", "mode": "2560x1440@143.97", "position": "0x0",
             "scale": "1", "transform": 0,
             "modes": ["2560x1440@143.97", "2560x1440@120.00", "2560x1440@59.95", "1920x1080@143.86", "1920x1080@120.00",
                       "1920x1080@60.00", "1280x720@60.00"]},
            {"name": "DP-8", "description": "Dell P2419H", "mode": "1920x1080@60.00", "position": "2560x-240",
             "scale": "1", "transform": 1, "modes": ["1920x1080@60.00", "1920x1080@50.00", "1680x1050@59.95", "1280x720@60.00"]},
        ],
        "live": True, "configured": ["DP-8"], "known": True,
    },
}


def layout(req):
    name = req["seat"]
    s = next((x for x in S["seats"] if x["seat"] == name), None)
    if not is_admin() and not (s and s["user"] == ME):
        return refuse(f"not your seat: {name}")
    lay = LAYOUTS.setdefault(name, {"saved": {}, "screens": [], "live": bool(s and s["user"] != "-"),
                                     "configured": [], "known": True})
    out = req.get("output")
    if out:
        if req.get("forget"):
            lay["saved"].pop(out, None)
        else:
            p = req["place"]
            lay["saved"][out] = p
            for sc in lay["screens"]:
                if sc["name"] == out:
                    if "position" in p:
                        sc["position"] = p["position"]
                    if "scale" in p:
                        sc["scale"] = p["scale"]
                    if "transform" in p:
                        sc["transform"] = p["transform"]
                    if "mode" in p:
                        sc["mode"] = p["mode"] if "@" in p["mode"] else p["mode"] + "@60.00"
        changed("layouts")
    return {"ok": True, "layout": {"seat": name, **lay}}


# what only asks how things are
READS = {"hello", "status", "outputs", "devices", "media", "audio", "policy", "setups", "notices", "watch", "again"}
TIMERS = []


def remember(req):
    if ASKED and req.get("op") not in READS and set(req) - {"op", "id"}:
        with open(ASKED, "a") as f:
            f.write(json.dumps(req) + "\n")


def again():
    """The household as it was at the start, for the next test."""
    while TIMERS:
        TIMERS.pop().cancel()
    for now, first in zip((S, NUMBERS, COLOURS), copy.deepcopy(START)):
        now.clear()
        now.update(first)
    changed("seats", "outputs", "devices", "media", "audio", "policy", "setups", "settings")


def answer(req):
    op = req.get("op")
    ok = {"ok": True}
    remember(req)
    if op == "again":
        again()
        return ok
    if op == "layout":
        return layout(req)
    if op == "keyboard":
        kept = S.setdefault("keyboards", {})
        seat = req.get("seat", "")
        if req.get("forget"):
            kept.pop(seat, None)
        elif req.get("layout"):
            kept[seat] = {"layout": req["layout"], "variant": req.get("variant", "")}
        return {**ok, "keyboard": {"seat": seat, "kept": kept.get(seat), "computer": {"layout": "it", "variant": ""},
                                   "now": "login-screen"}}
    if op == "hello":
        return {**ok, "version": 1, "daemon": "0.2.0", "provider": True, "login_screen": S["login_screen"]}
    if op == "status":
        # HYPRSEAT_SHOT_ERROR=<seat>: that seat's compositor does not answer
        hung = os.environ.get("HYPRSEAT_SHOT_ERROR")
        seats = [{**x, "state": "error"} if x["seat"] == hung else x for x in S["seats"]]
        mine = own_seats()
        if mine is not None:
            seats = [x if x["seat"] in mine else hidden(x) for x in seats]
        return {**ok, "seats": seats}
    if op == "outputs":
        mine = own_seats()
        return {**ok, "outputs": S["outputs"] if mine is None else [o for o in S["outputs"] if o["seat"] is None or o["seat"] in mine]}
    if op == "devices":
        mine = own_seats()
        return {**ok, "devices": S["devices"] if mine is None else seen_devices(S["devices"], mine)}
    if op == "media":
        media = [{**m, "doors": [{**d, **({"open": S["open"][(m["device"], d["user"])]} if (m["device"], d["user"]) in S["open"] else {})}
                                 for d in m["doors"]]} for m in S["media"]]
        media = media if is_admin() else [
            {**m, "doors": [d for d in m["doors"] if d["user"] == ME]} for m in media
            if any(d["user"] == ME for d in m["doors"]) or ME in m["ejected"]]
        return {**ok, "media": media}
    if op == "audio":
        if not is_admin():
            return refuse("only admins see where audio goes")
        if req.get("output"):
            for a in S["audio"]:
                if a["output"] == req["output"]:
                    o = next(o for o in S["outputs"] if o["name"] == a["output"])
                    a["to"], a["detached"] = (req["to"], True) if req.get("to") else (o["seat"] or "seat0", False)
            changed("audio")
        return {**ok, "audio": S["audio"]}
    if op == "policy":
        return {**ok, "policy": S["policy"]}
    if op == "policy-edit":
        if not is_admin():
            return refuse("only admins can change who may do what")
        role = {"admin": "admins", "user": "users", "lender": "lenders"}.get(req["role"])
        if req["role"] == "greeter":
            S["policy"]["greeter"] = req["name"] if req["add"] else None
        elif role:
            lst = S["policy"][role]
            if req["add"] and req["name"] not in lst:
                lst.append(req["name"])
            if not req["add"]:
                if role == "admins" and lst == [req["name"]]:
                    return refuse("the last admin cannot be removed")
                S["policy"][role] = [x for x in lst if x != req["name"]]
        changed("policy")
        return {**ok, "policy": S["policy"]}
    if op == "login-screen":
        S["login_screen"] = bool(req["on"])
        changed("policy")
        return {**ok, "login_screen": S["login_screen"]}
    if op == "setups":
        if not is_admin():
            return {**ok, "setups": []}
        return {**ok, "setups": S["setups"], "current": current()}
    if op == "settings":
        for k in ("transition", "notices", "countdown", "hue", "terminal"):
            if k in req:
                if not is_admin():
                    return refuse("only admins change what holds for everyone")
                S["settings"][k] = req[k]
                changed("settings")
        return {**ok, "settings": S["settings"], "terminals": ["foot", "kitty"]}
    if op == "notices":
        return {**ok, "notices": [n for n in S["notices"] if n.get("user") == ME]}
    if op == "show":
        return ok
    if op == "seat-colour":
        COLOURS[req["seat"]] = req["colour"]
        for s in S["seats"]:
            if s["seat"] == req["seat"]:
                s["colour"] = req["colour"]
        changed("seats")
        return ok
    if op == "stop":
        s = next((x for x in S["seats"] if x["seat"] == req["seat"]), None)
        if not s:
            return refuse(f"no seat {req['seat']}")
        if req.get("grace") and s["user"] != "-":
            s["stopping"] = int(time.time()) + req["grace"]
            notice("stopping", s["user"], seat=s["seat"], by=ME, until=s["stopping"], name=s["seat"])
            changed("seats")
            TIMERS.append(threading.Timer(req["grace"], lambda: (LOCK.acquire(), stop(req["seat"]), LOCK.release())))
            TIMERS[-1].start()
            return {**ok, "until": s["stopping"]}
        return stop(req["seat"])
    if op == "start":
        if any(s["seat"] == req["seat"] for s in S["seats"]):
            return refuse(f"seat {req['seat']} already exists")
        n = NUMBERS.get(req["seat"]) or min(set(range(2, 17)) - set(NUMBERS.values()))
        NUMBERS[req["seat"]] = n
        new = seat(req["seat"], req.get("user"), req["outputs"], req["devices"], n, state="starting")
        new["colour"] = COLOURS.get(req["seat"], n)
        S["seats"].append(new)
        for o in S["outputs"]:
            if o["name"] in req["outputs"]:
                o["seat"], o["enabled"] = req["seat"], True
        for d in S["devices"]:
            if d["id"] in req["devices"] or any(d["id"].startswith(p + ".") or d["id"].startswith(p + ":")
                                                for p in req["devices"]):
                d["seat"] = req["seat"]
        changed("seats", "outputs", "devices")
        LOCK.release()
        time.sleep(2.5)
        LOCK.acquire()
        new["state"] = "running" if req.get("user") else "greeter"
        changed("seats", "setups")
        return ok
    if op == "assign":
        if not is_admin():
            return refuse("only admins move devices")
        for d in S["devices"]:
            if d["id"] == req["device"]:
                d["seat"] = req.get("seat")
        for s in S["seats"]:
            s["devices"] = [x for x in s["devices"] if x != req["device"]]
            if s["seat"] == req.get("seat"):
                s["devices"].append(req["device"])
        changed("devices", "seats")
        return ok
    if op == "share":
        for d in S["devices"]:
            if d["id"] == req["device"]:
                d["shared"] = req["with"]
        changed("devices", "media")
        return ok
    if op == "eject":
        m = next((m for m in S["media"] if m["device"] == req["device"]), None)
        if not m:
            return refuse("nothing of that device is mounted")
        user = req.get("user") or ME
        if req.get("user") and not is_admin():
            return refuse("only admins eject for others")
        opened = S["open"].get((req["device"], user))
        if opened and not req.get("force"):
            if req.get("wait"):
                notice("eject-request", user, device=req["device"], name=m["label"], by=ME,
                       files=[os.path.basename(f["path"]) for f in opened])
                return {**ok, "waiting": True}
            return refuse("files are open there: close them, or eject with force", open=opened,
                          busy=[f"{f['program']} ({f['pid']})" for f in opened])
        S["open"].pop((req["device"], user), None)
        m["doors"] = [d for d in m["doors"] if d["user"] != user]
        if user not in m["ejected"]:
            m["ejected"].append(user)
        unplug = [m["dev"]] if not m["doors"] else []
        if unplug:
            notice("unplug", user, device=req["device"], name=m["label"])
        changed("media")
        return {**ok, "unplug": unplug, "media": [m]}
    if op == "unlock":
        m = next((m for m in S["media"] if m["device"] == req["device"] and m.get("locked")), None)
        if not m:
            return refuse("nothing on it is locked")
        # the stand-in's own passphrase
        if req.get("passphrase") != "prova":
            return refuse("wrong passphrase")
        m.update({"locked": False, "fstype": "vfat", "label": "CRUZER", "dev": "/dev/dm-0", "used": 9_000_000_000,
                  "doors": [{"user": "marco", "path": "/run/media/marco/CRUZER", "readonly": False}]})
        changed("media")
        return ok
    if op == "format":
        if req.get("fs", "exfat") not in ("exfat", "vfat", "ext4"):
            return refuse("no filesystem")
        time.sleep(1.5)
        return ok
    if op == "mount":
        m = next((m for m in S["media"] if m["device"] == req["device"]), None)
        if not m:
            return refuse("nothing to open again")
        m["ejected"] = [u for u in m["ejected"] if u != ME]
        m["doors"].append({"user": ME, "path": f"/run/media/{ME}/{m['label']}", "readonly": False})
        changed("media")
        return ok
    if op == "identify":
        exclude = set(req.get("exclude", []))
        LOCK.release()
        time.sleep(2)
        LOCK.acquire()
        # what someone can press or move: input, not built in
        pool = [d for d in S["devices"] if d["present"] and d["selectable"] and not d["hub"] and d["removable"] != "fixed"
                and set(d["kinds"]) & {"keyboard", "pointer", "touchpad", "controller"}
                and (req.get("held") or (not d["seat"] and not d["shared"]))]
        for d in pool:
            if d["id"] not in exclude:
                kind = "pointer" if "pointer" in d["kinds"] else "keyboard" if "keyboard" in d["kinds"] else d["kinds"][0]
                return {**ok, "identified": {"device": d["id"], "name": d["name"], "kind": kind, "seat": d["seat"],
                                              "shared": d["shared"]}}
        return ok
    if op == "setup-apply":
        u = next((u for u in S["setups"] if u["name"] == req["name"]), None)
        if not u:
            return refuse(f"no setup {req['name']}")
        names = {x["seat"] for x in u["seats"]}
        for s in list(S["seats"]):
            if s["seat"] not in names:
                stop(s["seat"])
        for x in u["seats"]:
            if not any(s["seat"] == x["seat"] for s in S["seats"]):
                answer({"op": "start", "seat": x["seat"], "user": x["user"], "outputs": x["outputs"], "devices": x["devices"]})
        changed("setups")
        return {**ok, "problems": []}
    if op == "setup-save":
        seats = [{"seat": s["seat"], "outputs": s["outputs"], "devices": s["devices"],
                  "user": None if s["user"] == "-" else s["user"]} for s in S["seats"] if s["seat"] in req["seats"]]
        S["setups"] = [u for u in S["setups"] if u["name"] != req["name"]]
        shares = [{"device": d["id"], "with": d["shared"]} for d in S["devices"] if d["id"] in req.get("shares", [])]
        audio = [{"output": a["output"], "to": a["to"]} for a in S["audio"] if a["output"] in req.get("audio", [])]
        S["setups"].append({"name": req["name"], "owner": ME, "starts": req["starts"], "seats": seats, "shares": shares,
                            "audio": audio})
        changed("setups")
        return {**ok, "setups": S["setups"]}
    if op == "setup-edit":
        u = next((u for u in S["setups"] if u["name"] == req["name"]), None)
        if not u:
            return refuse(f"no setup {req['name']}")
        if req.get("rename"):
            u["name"] = req["rename"]
        if req.get("starts"):
            u["starts"] = req["starts"]
        if "seats" in req:
            u["seats"] = [x for x in u["seats"] if x["seat"] in req["seats"]]
        if "shares" in req:
            u["shares"] = [x for x in u["shares"] if x["device"] in req["shares"]]
        if "audio" in req:
            u["audio"] = [x for x in u["audio"] if x["output"] in req["audio"]]
        changed("setups")
        return {**ok, "setups": S["setups"]}
    if op == "setup-delete":
        S["setups"] = [u for u in S["setups"] if u["name"] != req["name"]]
        changed("setups")
        return {**ok, "setups": S["setups"]}
    if op == "recover":
        return {**ok, "recovered": []}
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
            with LOCK:
                resp = answer(req)
            conn.send(json.dumps(resp).encode())
    except (OSError, ValueError):
        return


# Other households, for looking at what the mockup's does not have:
#   HYPRSEAT_SHOT_SEATS=<n>      n seats: 0, none (the empty page); more than four, the rest on screens
#                                of their own (up to 16)
#   HYPRSEAT_SHOT_STATE=<seat>:<state>,...   those seats in that state (starting, waiting, ...)
#   HYPRSEAT_SHOT_NOTICES=<kind>,...   those notices to whoever looks, after 5 s
#                                (HYPRSEAT_SHOT_NOTICES_AFTER), as the service sends them
#   HYPRSEAT_SHOT_DESKTOP=1      a desktop PC: no built-in keyboard or touchpad, so the Main seat's
#                                only USB keyboard stays (`last`), as the service says
ENGLISH = {"bimbi": "kids", "ospite": "guest", "Serata": "Evening", "Casa piena": "Full house",
           "Compiti": "Homework", "tesi.odt": "thesis.odt", "foto-": "photo-", "film/serata": "films/evening",
           "Hub USB a 4 porte": "4-port USB hub", "Controller Xbox": "Xbox Controller"}


def in_english(x):
    """The household with the names an English page shows, wherever they are."""
    if isinstance(x, str):
        for it, en in ENGLISH.items():
            x = x.replace(it, en)
        return x
    if isinstance(x, dict):
        return {in_english(k): in_english(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return type(x)(in_english(v) for v in x)
    return x


NAMES = ["cucina", "sala", "ufficio", "ospiti", "lab", "garage", "soffitta", "veranda", "taverna",
         "mansarda", "studio2", "camera"]


def household():
    if os.environ.get("HYPRSEAT_SHOT_LANG") == "en":
        S.update(in_english(S))
        NUMBERS.update(in_english(NUMBERS))
    n = os.environ.get("HYPRSEAT_SHOT_SEATS")
    if n is not None:
        n = max(0, min(16, int(n)))
        keep = S["seats"][:n]
        for o in S["outputs"]:
            if o["seat"] and o["seat"] not in [x["seat"] for x in keep]:
                o["seat"], o["enabled"] = None, False
        for d in S["devices"]:
            if d["seat"] and d["seat"] not in [x["seat"] for x in keep]:
                d["seat"] = None
        for i in range(len(keep), n):
            name = NAMES[i - 4]
            S["outputs"].append(out(f"DP-{10 + i}", "DEL", "P2422H", "1920x1080", name))
            keep.append(seat(name, None, [f"DP-{10 + i}"], [], i + 2, state="greeter"))
        S["seats"] = keep
    if os.environ.get("HYPRSEAT_SHOT_DESKTOP"):
        S["devices"] = [d for d in S["devices"] if not (d["removable"] == "fixed" and not d["selectable"])]
        for d in S["devices"]:
            if d["id"] == "4-1:1a2c:4c5e":
                d["selectable"], d["last"] = False, "keyboard"
    for pair in filter(None, os.environ.get("HYPRSEAT_SHOT_STATE", "").split(",")):
        name, state = pair.split(":")
        for x in S["seats"]:
            if x["seat"] == name:
                x["state"] = state


def notices_later():
    """HYPRSEAT_SHOT_NOTICES=unplug,eject-request,...: those notices to whoever looks, a few seconds
    after the start (the ones already there at the start are not news)."""
    kinds = [k for k in os.environ.get("HYPRSEAT_SHOT_NOTICES", "").split(",") if k]
    if not kinds:
        return
    seat = next((x["seat"] for x in S["seats"] if x.get("user") == ME), "tv")
    each = {
        "unplug": dict(device="1-4.4:0781:5581", name="SANDISK"),
        "eject-request": dict(device="1-4.4:0781:5581", name="SANDISK", by=ADMIN,
                              files=["/run/media/giulia/SANDISK/tesi.odt", "/run/media/giulia/SANDISK/foto-23.jpg"]),
        "stopping": dict(seat=seat, by=ADMIN, until=int(time.time()) + 60, name=seat),
        "device-added": dict(device="1-4.3:054c:0ce6", name="DualSense"),
        "device-removed": dict(device="1-2:045e:0b12", name="Controller Xbox"),
        "shared": dict(device="3-5:1058:25a2", name="WD", readonly=True),
    }
    if os.environ.get("HYPRSEAT_SHOT_LANG") == "en":
        each = in_english(each)

    def later():
        time.sleep(float(os.environ.get("HYPRSEAT_SHOT_NOTICES_AFTER", "5")))
        for k in kinds:
            notice(k, ME, **each.get(k, {}))
            time.sleep(0.4)

    threading.Thread(target=later, daemon=True).start()


def main():
    path = sys.argv[1]
    if os.path.exists(path):
        os.unlink(path)
    household()
    global START
    START = copy.deepcopy((S, NUMBERS, COLOURS))
    fixtures()
    notices_later()
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    srv.bind(path)
    srv.listen(16)
    while True:
        conn, _ = srv.accept()
        threading.Thread(target=serve, args=(conn,), daemon=True).start()


if __name__ == "__main__":
    main()
