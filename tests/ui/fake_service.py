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
it; nothing real is touched. It refuses what the real one does, in its words (daemon/src/server.rs).

The tests (person.py) ask it for more, which the real one has not, from FOR_TESTS: what happens in the
household, and what somebody else asks (`as`)."""
import copy
import getpass
import itertools
import json
import os
import re
import socket
import sys
import threading
import time
import traceback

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


DISKS = itertools.count(40)


def dev(id, name, kinds, seat=None, removable="removable", hub=False, shared=(), present=True, selectable=True, about=None):
    d = {"id": id, "name": name, "removable": removable, "selectable": selectable, "hub": hub, "seat": seat,
         "shared": list(shared), "kinds": kinds, "present": present}
    if about:
        d["about"] = about
    if "storage" in kinds:
        d["disks"] = [{"seq": next(DISKS), "size": 64_000_000_000}]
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
        dev("1-7:0408:5473", "Integrated Camera", ["webcam"], removable="fixed", selectable=False),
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
        # nothing on it is recognised: new, encrypted or damaged
        dev("3-3:18a5:0302", "Verbatim Store 'n' Go", ["storage"], seat="ospite"),
        dev("2-1:046d:c534", "Logitech MK270", ["keyboard", "pointer"], seat="bimbi"),
        dev("3-2:1997:2433", "Rii mini K12", ["keyboard", "touchpad"], seat="ospite"),
        dev("1-2:045e:0b12", "Controller Xbox", ["controller"], seat="tv", present=False),
        dev("3-4:0b0e:24b4", "Jabra Evolve2 30", ["audio"]),
        dev("2-2", "Logitech Unifying", ["port", "keyboard"], seat="bimbi", present=False),
        dev("3-5:1058:25a2", "WD Elements", ["storage"], shared=["seat0", "studio:ro"]),
        dev("3-6:0951:1666", "Kingston DataTraveler", ["storage"], shared=["seat0"]),
        # on the main seat, not mounted by Hyprseat: the desktop opens it
        dev("3-7:090c:1000", "Samsung Flash Drive", ["storage"]),
        dev("4-1:1a2c:4c5e", "USB Keyboard", ["keyboard"]),
        dev("4-2:093a:2510", "Optical Mouse", ["pointer"]),
        # a USB 3 hub: two hubs to the kernel, on the two ports of one connector
        dict(dev("4-3:2109:2815", "USB2.0 Hub", ["hub"], hub=True, about={"speed": 480}), peer="5-3:2109:0815"),
        dict(dev("5-3:2109:0815", "USB3.0 Hub", ["hub"], hub=True, about={"speed": 5000}), peer="4-3:2109:2815"),
        dev("4-3.4:1532:0098", "Razer DeathAdder Essential", ["pointer"], about={"speed": 12, "power": 500}),
        dev("5-3.2:0951:1666", "DataTraveler 3.0", ["storage"], about={"speed": 5000, "power": 144}),
        # paired with the computer, off: nobody's, and a seat's
        dev("bt:00:11:22:33:44:55", "Test Keyboard", ["keyboard"], present=False),
        dev("bt:00:11:22:33:44:66", "Test Mouse", ["pointer"], seat="ospite", present=False),
    ],
    "seats": [
        seat("tv", "giulia", ["HDMI-A-1"], ["1-4", "1-2:045e:0b12"], 2),
        seat("studio", "marco", ["DP-2"], ["2-3:05ac:024f", "2-4:046d:c53f", "2-5:0781:5583"], 3),
        seat("bimbi", None, ["DP-3"], ["2-1:046d:c534", "2-2"], 4, state="greeter"),
        seat("ospite", "sara", ["HDMI-A-2"], ["3-2:1997:2433", "3-3:18a5:0302", "bt:00:11:22:33:44:66"], 5),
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
        # the main seat's own: its desktop opens them, the service would for a seat (see `doors`)
        {"device": "3-7:090c:1000", "dev": "/dev/sdf1", "fstype": "exfat", "label": "PHOTOS", "size": 128_000_000_000,
         "used": 51_000_000_000, "ejected": [], "doors": []},
        {"device": "5-3.2:0951:1666", "dev": "/dev/sdg1", "fstype": "vfat", "label": "MUSIC", "size": 32_000_000_000,
         "used": 20_000_000_000, "ejected": [], "doors": []},
        {"device": "3-3:18a5:0302", "dev": "/dev/sdf", "fstype": "", "label": "", "size": 8_000_000_000,
         "ejected": [], "doors": [], "problem": "unrecognised"},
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
    "policy": {"admins": [ADMIN], "users": ["giulia", "marco", "sara", "leo"], "lenders": [],
               "greeter": "hyprseat-greeter", "allow_ports": []},
    "setups": [
        {"name": "Serata", "owner": ADMIN, "starts": "outputs",
         "seats": [{"seat": "tv", "outputs": ["HDMI-A-1"], "devices": ["1-4", "1-2:045e:0b12"], "user": "giulia"},
                   {"seat": "studio", "outputs": ["DP-2"], "devices": ["2-3:05ac:024f", "2-4:046d:c53f", "2-5:0781:5583"], "user": "marco"},
                   {"seat": "bimbi", "outputs": ["DP-3"], "devices": ["2-1:046d:c534", "2-2"], "user": None},
                   {"seat": "ospite", "outputs": ["HDMI-A-2"], "devices": ["3-2:1997:2433", "3-3:18a5:0302"], "user": "sara"}],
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
    # how long formatting takes, in seconds
    "formatting": 1.5,
}
for m in S["media"]:
    next(d for d in S["devices"] if d["id"] == m["device"])["disks"][0]["size"] = m["size"]
# seat numbers given so far: they stay with the name
NUMBERS = {"tv": 2, "studio": 3, "bimbi": 4, "ospite": 5, "lab": 6}
# colours given to seats before they start
COLOURS = {}
LOCK = threading.Lock()
WATCHERS = []
# what each kind of event was last sent for
TOLD = {}
# who asks: another than ME when a test says so
ASKS = threading.local()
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
        {"id": "kept-off", "status": "ok", "detail": ""},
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
    for c in doctor["checks"]:
        c.update(S.get("doctor", {}).get(c["id"], {}))
    started = {s["seat"]: NOW - 3600 - 600 * i - 60 for i, s in enumerate(S["seats"])}
    for name, v in (("sessions", sess), ("dpms", dpms), ("accounts", accounts), ("doctor", doctor),
                    ("started", started)):
        tmp = os.path.join(FIX, name + ".json.new")
        with open(tmp, "w") as f:
            json.dump(v, f)
        os.replace(tmp, os.path.join(FIX, name + ".json"))


def changed(*kinds):
    """An event for each of these, and for whatever else is not as last told."""
    settle()
    fixtures()
    now = {k: json.dumps(S[k]) for k in ("seats", "devices", "outputs", "media", "audio", "policy", "setups", "notices", "settings")}
    # (who may use it hears of one that does not open too, and nothing else tells it)
    now["media"] += json.dumps([*S["open"].items(), *(users_of(m["device"]) for m in S["media"] if device(m["device"]))])
    now["setups"] += str(current())
    also = [k for k in now if k not in kinds and TOLD.get(k, now[k]) != now[k]]
    TOLD.update(now)
    for w in list(WATCHERS):
        for k in (*kinds, *also):
            try:
                w.send(json.dumps({"event": k}).encode())
            except OSError:
                if w in WATCHERS:
                    WATCHERS.remove(w)


def device(id):
    return next((d for d in S["devices"] if d["id"] == id), None)


def seat_called(name):
    return next((s for s in S["seats"] if s["seat"] == name), None)


def who_at(name):
    """Who is signed in at a seat ("seat0": the admin at theirs), if anyone is."""
    if name == "seat0":
        return ADMIN
    s = seat_called(name)
    return s["user"] if s and s["user"] != "-" and s["state"] != "starting" else None


def covers(claim, id):
    """Whether `claim` (a port, or one kind of device on it) holds the device `id`: there, or below it."""
    port, _, kind = claim.partition(":")
    of, _, what = id.partition(":")
    return of.startswith(port + ".") or of == port and (not kind or not what or kind == what)


def with_peer(claim):
    """The claim, and the other half of a USB 3 hub (one box, on two ports)."""
    port, _, kind = claim.partition(":")
    hub = next((d for d in S["devices"] if d.get("peer") and d["id"].split(":")[0] == port and covers(claim, d["id"])), None)
    return [claim] + ([hub["peer"] if kind else hub["peer"].split(":")[0]] if hub else [])


def held_by(claims, id):
    return any(covers(c, id) for claim in claims for c in with_peer(claim))


def overlap(a, b):
    return any(covers(x, y) or covers(y, x) for x in with_peer(a) for y in with_peer(b))


def users_of(id):
    """Who has a drive now, and whether to read only: its seat's user, or those it is shared with."""
    d = device(id)
    to = {w.removesuffix(":ro"): w.endswith(":ro") for w in d["shared"]} or ({d["seat"]: False} if d["seat"] else {})
    return {who_at(s): ro for s, ro in to.items() if who_at(s)}


def paired(d):
    """A Bluetooth device the computer knows: it counts while it is off too."""
    return d["id"].startswith("bt:") and not d.get("unpaired")


def main_loses(claims):
    """What the main seat would have none left of without these: its last keyboard or mouse stays."""
    main = [d for d in S["devices"] if (d["present"] or paired(d)) and not d["seat"]
            and (not d["shared"] or "seat0" in d["shared"])]
    for what, kinds in (("keyboard", {"keyboard"}), ("pointer", {"pointer", "touchpad"})):
        having = [d for d in main if kinds & set(d["kinds"])]
        if having and all(held_by(claims, d["id"]) for d in having):
            return what
    return None


def main_keeps(what):
    return refuse(f"that would leave the main seat without a {'keyboard' if what == 'keyboard' else 'mouse'}: its last one stays")


def settle():
    """What follows from the seats' claims and the shares: whose each device is, no word of an unplugged one
    that no seat waits for, and the drives open for whoever has them (but not for who ejected them)."""
    for d in S["devices"]:
        d["seat"], had = next(((s["seat"], c) for s in S["seats"] for c in s["devices"] if held_by([c], d["id"])), (None, None))
        by, d["shared"] = next(((c, w) for c, w in S["shares"].items() if held_by([c], d["id"])), (None, []))
        # the hub or port it was given or shared with, if not by itself
        d["claim"] = had or by
        if d["claim"] in (None, d["id"]) or not d["present"]:
            del d["claim"]
    S["devices"] = [d for d in S["devices"] if d["present"] or d["seat"] or paired(d)]
    for m in S["media"]:
        problem = m.get("problem")
        shut = m.get("locked") or problem not in (None, "unclean") or not device(m["device"])
        # (what a test says is open on one volume only of a device: `set_up`)
        opened = {x["user"]: {"open": x["open"]} for x in m["doors"] if "open" in x}
        # (`readonly`: its lock switch)
        locked = problem == "unclean" or m.get("readonly", False)
        m["doors"] = [{"user": u, "path": f"/run/media/{u}/{m['label']}", "readonly": ro or locked, **opened.get(u, {})}
                      for u, ro in ({} if shut else users_of(m["device"])).items() if u not in m["ejected"]]
    for d in S["devices"]:
        last = main_loses([d["id"]])
        d.pop("last", None)
        if d["removable"] != "fixed":
            d["selectable"] = not last
        if last:
            d["last"] = last
        # what a test says of it (`put-device`) stays so
        d.update(S.get("told", {}).get(d["id"], {}))


def running():
    """The seats, as a setup saves them."""
    return [{"seat": s["seat"], "outputs": list(s["outputs"]), "devices": list(s["devices"]),
             "user": None if s["user"] == "-" else s["user"]} for s in S["seats"]]


def same(a, b):
    key = lambda s: (s["seat"], sorted(s["outputs"]), sorted(s["devices"]), s["user"])
    return key(a) == key(b)


def current():
    """The setup whose seats are exactly those running."""
    run = running()
    return next((u["name"] for u in S["setups"] if len(u["seats"]) == len(run) and
                 all(any(same(x, r) for r in run) for x in u["seats"])), None)


def refuse(message, **extra):
    return {"ok": False, "error": {"kind": "refused", "message": message}, **extra}


def me():
    return getattr(ASKS, "who", None) or ME


def is_admin():
    return me() in S["policy"]["admins"]


def not_admin():
    return refuse(f"{me()} is not an admin (policy: admin)")


# what the service tells someone who is not an admin: their own seats as they are; of the others
# the name, number, colour and state; not the other seats' screens and devices, nor the paired
# Bluetooth ones that are off, nor the setups
def own_seats():
    """The seats of whoever asks; None: they see all."""
    return None if is_admin() else [s["seat"] for s in S["seats"] if s["user"] == me()]


def hidden(s):
    return {"seat": s["seat"], "user": "", "outputs": [], "devices": [], "state": s["state"], "pid": None,
            "number": s["number"], "colour": s["colour"], "hidden": True}


def seen_devices(devices, mine):
    ours = lambda s: s.removesuffix(":ro") in mine
    seen = []
    for d in devices:
        if d["seat"] in mine:
            seen.append(d)
        elif not d["present"] and d["seat"] is None:
            continue
        elif d["seat"] is None or any(ours(s) for s in d["shared"]):
            seen.append({**d, "shared": [s for s in d["shared"] if ours(s) or s.removesuffix(":ro") == "seat0"]})
    return seen


def seen_media():
    """What is on the drives, as the service tells whoever asks: to an admin all, to the others their own;
    those that do not open too."""
    mine, seen = lambda u: is_admin() or u == me(), []
    for m in S["media"]:
        d = device(m["device"])
        if not d or not d["present"]:
            continue
        doors = [{**x, **({"open": o} if (o := S["open"].get((d["id"], x["user"]))) else {})}
                 for x in m["doors"] if mine(x["user"])]
        ejected = [u for u in m["ejected"] if mine(u)]
        if doors or ejected or (m.get("locked") or m.get("problem")) and any(mine(u) for u in users_of(d["id"])):
            # what is not there is left out
            left_out = {"size": None, "used": None, "problem": None, "ejected": [], "locked": False}
            seen.append({k: v for k, v in {**m, "doors": doors, "ejected": ejected}.items()
                         if k not in ("sealed", "readonly") and (k not in left_out or v != left_out[k])})
    return seen


def notice(kind, user, **f):
    if not user:
        return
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
    if not is_admin() and not (s and s["user"] == me()):
        return refuse(f"{name} is not your seat")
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
READS = {"hello", "status", "outputs", "devices", "media", "policy", "setups", "notices", "watch", "again"}
TIMERS = []
LOOKED = [0]  # how many times someone read the notices
FULL = {"until": 0.0}


def remember(req):
    # some only ask while they say no more than of which seat
    asks = {"op", "id", "v"} | ({"seat"} if req.get("op") in ("keyboard", "layout") else set())
    if ASKED and req.get("op") not in READS | set(FOR_TESTS) and set(req) - asks:
        with open(ASKED, "a") as f:
            f.write(json.dumps(req) + "\n")


# how many times the household started over
OVER = [0]


class StartedOver(Exception):
    """The next test began while somebody was still waiting for an answer: nothing comes of it there."""


def pause(seconds):
    """While something takes its time, the others may ask."""
    of = OVER[0]
    LOCK.release()
    time.sleep(seconds)
    LOCK.acquire()
    if OVER[0] != of:
        raise StartedOver


def full(seconds):
    """For the tests: no connection is served for that long, and those there are end (`admit`)."""
    FULL["until"] = time.monotonic() + seconds
    while WATCHERS:
        hang_up(WATCHERS.pop())


def admit(conn):
    if time.monotonic() > FULL["until"]:
        threading.Thread(target=serve, args=(conn,), daemon=True).start()
        return
    # as the service does: answered before they ask
    conn.send(json.dumps(refuse("you have too many connections to the service: close some first")).encode())
    conn.close()


def again():
    """The household as it was at the start, for the next test."""
    OVER[0] += 1
    while TIMERS:
        TIMERS.pop().cancel()
    for now, first in zip((S, NUMBERS, COLOURS, LAYOUTS), copy.deepcopy(START)):
        now.clear()
        now.update(first)
    NEXT.clear()
    changed("seats", "outputs", "devices", "media", "audio", "policy", "setups", "settings", "layouts")


# ---- what the tests alone ask: what happens in the household ----

# the answer that a request of a kind gets next, whatever the household is like
NEXT = {}


def goes_unplugged(id):
    """Somebody unplugs it, with what hangs from it."""
    for d in S["devices"]:
        if covers(id, d["id"]):
            d["present"] = False
    changed()


def is_plugged_in(id):
    for d in S["devices"]:
        if d["id"] == id:
            d["present"] = True
            for x in d.get("disks", []):
                x["seq"] = next(DISKS)
    if not device(id):
        S["devices"].append(copy.deepcopy(next(d for d in START[0]["devices"] if d["id"] == id)))
    changed()


def closes_files(device, user):
    """They close what they have open there: an eject that waited for it goes on."""
    S["open"].pop((device, user), None)
    by = S.get("ejecting", {}).pop((device, user), None)
    if by:
        close_door(device, user, by)
    changed()


def desktop_screen(output, on):
    """The main seat's desktop gave it (`household-hyprctl`), or took it back."""
    next(o for o in S["outputs"] if o["name"] == output)["enabled"] = on
    changed()


def answers_next(to, answer):
    NEXT[to] = answer


def is_swapped(device):
    """The stick is pulled out, and another of the same model plugged in there."""
    next(d for d in S["devices"] if d["id"] == device)["disks"][0]["seq"] = next(DISKS)
    changed()


def set_up(devices={}, media=(), formatting=None):
    """`devices`, by id, are plugged in or change (as in `dev`), or are pulled out (null); `media` are
    what is found on them; `formatting` takes that long."""
    for id, now in devices.items():
        if now is None:
            S["devices"] = [d for d in S["devices"] if d["id"] != id]
            S["media"] = [m for m in S["media"] if m["device"] != id]
            for s in S["seats"]:
                s["devices"] = [c for c in s["devices"] if c != id]
            S["shares"].pop(id, None)
            continue
        d = device(id)
        if not d:
            d = dev(id, now["name"], now["kinds"])
            S["devices"].append(d)
        d.update(now)
        if d["seat"] and not held_by(seat_called(d["seat"])["devices"], id):
            seat_called(d["seat"])["devices"].append(id)
    S["media"] = [m for m in S["media"] if all(m["device"] != new["device"] for new in media)] + list(media)
    S["formatting"] = formatting or S["formatting"]
    changed()


def drive_is(device, now, more=None):
    """A drive is found to be so, with another volume on it too (`more`)."""
    m = next(m for m in S["media"] if m["device"] == device)
    m.update(now)
    if more:
        S["media"].insert(S["media"].index(m) + 1, {"device": device, "doors": [], "ejected": [], **more})
    changed()


def is_there(device):
    """One more device, or that one as it is from now."""
    new = {**dev(device["id"], device["name"], device["kinds"]), **device}
    S["devices"] = [d for d in S["devices"] if d["id"] != new["id"]] + [new]
    if new["seat"] and not held_by(seat_called(new["seat"])["devices"], new["id"]):
        seat_called(new["seat"])["devices"].append(new["id"])
    S.setdefault("told", {})[new["id"]] = {k: v for k, v in device.items() if k in ("selectable", "last")}
    changed()


def is_pressed(device=None):
    """Somebody presses a key of it, or moves it: what `identify` waits for, and from now on it finds
    nothing by itself."""
    S["pressed"] = device, time.monotonic()


def doctor_finds(check, status, detail=""):
    """What the doctor says of one of its checks from now on."""
    S.setdefault("doctor", {})[check] = {"status": status, "detail": detail}
    fixtures()


def signs_out(seat):
    """Whoever is at a seat: its login screen again."""
    seat_called(seat).update(user="-", state="greeter")
    changed()


def is_told(kind, **f):
    """Whoever looks gets a notice."""
    notice(kind, ME, **f)


def notices_are(notices=None):
    """All the notices there are from now on, for whoever looks. How many times somebody did."""
    if notices is not None:
        S["notices"] = [{"user": ME, "name": "", "files": [], **n} for n in notices]
        changed("notices")
    return {"looked": LOOKED[0]}


FOR_TESTS = {"again": again, "unplug": goes_unplugged, "plug": is_plugged_in, "close-files": closes_files, "desktop": desktop_screen,
             "next": answers_next, "press": is_pressed, "signs-out": signs_out, "doctor-finds": doctor_finds,
             "swap": is_swapped, "set": set_up, "drive": drive_is, "put-device": is_there, "notice": is_told,
             "notices-are": notices_are, "full": full}


def close_door(id, user, by):
    """A drive is `user`'s no more, ejected by `by`; when they were the last who had it, both are told."""
    S["open"].pop((id, user), None)
    m = next(m for m in S["media"] if m["device"] == id)
    dev = m["dev"]
    m["ejected"].append(user)
    settle()
    if m["doors"]:
        return []
    lock_again(m)
    for who in sorted({by, user}):
        notice("unplug", who, device=id, name=device(id)["name"])
    return [dev]


def lock_again(m):
    """An encrypted one is locked once nobody has it open: whoever ejected it finds it open the next time."""
    if m.get("sealed"):
        m.update(m.pop("sealed"), ejected=[])


def label_for(fs, label):
    """The name as the filesystem keeps it, or why it cannot (daemon/src/volumes.rs)."""
    longest = {"exfat": 11, "vfat": 11, "ext4": 16}
    if fs not in longest:
        return None, f'no filesystem "{fs}" (exfat, vfat or ext4)'
    label = label.strip()
    if any(c == "/" or ord(c) < 32 or 127 <= ord(c) < 160 for c in label):
        return None, "the name has a character it cannot hold"
    if fs == "vfat":
        if not label.isascii():
            return None, "a FAT name is plain letters and digits"
        label = label.upper()
    if len(label.encode() if fs == "ext4" else label.encode("utf-16-le")) / (1 if fs == "ext4" else 2) > longest[fs]:
        return None, f"the name is too long ({longest[fs]}{' letters at most, an accented one counts as two' if fs == 'ext4' else ' at most'})"
    return label, None


def card(id):
    """The disk formatting that drive erases, or why it is not formatted."""
    d = device(id)
    if not d or not d["present"]:
        return None, f"{id} is not plugged in"
    cards = [x["seq"] for x in d["disks"] if x["size"]]
    if len(cards) == 1:
        return cards[0], None
    return None, f"{id} has several disks (a card reader?): not formatted" if cards else f"there is no card in {id}"


def drive_of(id, only=False):
    """Its refusal to who may not unlock it, or format it (`only`: nobody else has it), if so."""
    d = device(id)
    who = users_of(id) if d and (d["seat"] or d["shared"]) else {}
    if not who:
        return refuse(f"{id} is not on a seat that runs")
    if is_admin():
        return None
    if me() not in who:
        return refuse(f"{id} is not yours")
    if only and (who[me()] or len(who) > 1):
        return refuse(f"{id} is shared: an admin formats it")
    return None


def answer(req):
    op = str(req.get("op"))
    ok = {"ok": True}
    if op in FOR_TESTS:
        return {**ok, **(FOR_TESTS[op](**{k: v for k, v in req.items() if k != "op"}) or {})}
    if req.get("as"):
        ASKS.who = req.pop("as")
    else:
        ASKS.who = None
        remember(req)
    if op in NEXT:
        return NEXT.pop(op)
    if op == "layout":
        return layout(req)
    if op == "keyboard":
        kept, name = S.setdefault("keyboards", {}), req.get("seat", "")
        s = seat_called(name)
        if (req.get("forget") or req.get("layout")) and not is_admin() and not (s and s["user"] == me()):
            return refuse(f"{name} is not your seat")
        if req.get("forget"):
            kept.pop(name, None)
        elif req.get("layout"):
            kept[name] = {"layout": req["layout"], "variant": req.get("variant", "")}
        return {**ok, "keyboard": {"seat": name, "kept": kept.get(name), "computer": {"layout": "it", "variant": ""},
                                   "now": "" if not s else "login-screen" if s["state"] == "greeter" else "theirs"}}
    if op == "hello":
        return {**ok, "version": 1, "daemon": "0.2.0", "provider": is_admin(), "login_screen": S["login_screen"]}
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
        return {**ok, "media": seen_media()}
    if op == "audio":
        if not is_admin():
            return not_admin()
        if req.get("output"):
            if not any(a["output"] == req["output"] for a in S["audio"]):
                return refuse(f"{req['output']} has no audio")
            if req.get("to") not in (None, "seat0") and not seat_called(req["to"]):
                return refuse(f"no seat {req['to']}")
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
            return not_admin()
        name, role = req["name"], {"admin": "admins", "user": "users", "lender": "lenders", "greeter": "greeter"}.get(req["role"])
        if not role:
            return refuse(f'unknown role "{req["role"]}" (admin, user, greeter, lender)')
        if not re.fullmatch(r"[a-z0-9_][a-z0-9_-]{0,31}", name):
            return refuse(f'bad user name "{name}"')
        new = copy.deepcopy(S["policy"])
        if role == "greeter":
            new[role] = name if req["add"] else None if new[role] == name else new[role]
        elif not req["add"]:
            new[role] = [x for x in new[role] if x != name]
        elif name not in new[role]:
            new[role].append(name)
        if not new["admins"]:
            return refuse("that would leave the policy without an admin")
        both = next((u for u in new["admins"] if u in new["users"]), None)
        if both:
            return refuse(f"{both} cannot be both admin and user")
        if "root" in new["users"]:
            return refuse("a seat never runs as root")
        for u, what in [(new["greeter"], "greeter")] + [(u, "lender") for u in new["lenders"]]:
            others = {"greeter": new["admins"] + new["users"], "lender": new["admins"] + new["users"] + [new["greeter"]]}[what]
            if u and (u == "root" or u in others):
                return refuse(f"the {what} account {u} must have no other role")
        S["policy"] = new
        changed("policy")
        return {**ok, "policy": S["policy"]}
    if op == "login-screen":
        if not is_admin():
            return not_admin()
        S["login_screen"] = bool(req["on"])
        S["policy"]["lenders"] = [u for u in S["policy"]["lenders"] if u != "sddm"] + ["sddm"] * S["login_screen"]
        changed("policy")
        return {**ok, "login_screen": S["login_screen"], "policy": S["policy"]}
    if op == "setups":
        if not is_admin():
            return {**ok, "setups": []}
        return {**ok, "setups": S["setups"], "current": current()}
    if op == "settings":
        terminals = ["foot", "kitty"]
        if req.get("terminal") and req["terminal"] not in terminals:
            return refuse(f"no program {req['terminal']} is installed")
        new = {k: req[k] for k in ("transition", "notices", "countdown", "hue", "terminal") if k in req}
        if new:
            if not is_admin():
                return not_admin()
            S["settings"].update(new)
            if new.get("terminal") == "":
                del S["settings"]["terminal"]
            changed("settings")
        return {**ok, "settings": S["settings"], "terminals": terminals}
    if op == "notices":
        LOOKED[0] += 1
        return {**ok, "notices": [n for n in S["notices"] if n.get("user") == me()]}
    if op == "show":
        name = req["output"]
        o = next((o for o in S["outputs"] if o["name"] == name), None)
        s = next((s for s in S["seats"] if name in s["outputs"]), None)
        if s:
            return ok if is_admin() or s["user"] == me() else refuse(f"{name} is not your seat's")
        if not is_admin():
            return refuse(f"no seat has {name}")
        if not o or not o["connected"]:
            return refuse(f"nothing is plugged into {name}" if o else f"no screen {name}")
        return refuse(f"{name} is on the desktop: it shows there by itself") if o["enabled"] else ok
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
        if not is_admin():
            return refuse(f"seat {req['seat']} belongs to someone else")
        if req.get("grace") and s["user"] != "-":
            if s.get("stopping"):
                return {**ok, "until": s["stopping"]}
            s["stopping"] = int(time.time()) + req["grace"]
            notice("stopping", s["user"], seat=s["seat"], by=me(), until=s["stopping"])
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
        pause(req.get("takes", 2.5))
        new["state"] = "running" if req.get("user") else "greeter"
        changed("seats", "setups")
        return ok
    if op in ("assign", "share"):
        if not is_admin():
            return not_admin()
        id, to, shares = req["device"], req.get("seat"), S["shares"]
        share = [w.removesuffix(":ro") for w in req.get("with", [])]
        name = next((d["name"] for d in S["devices"] if covers(id, d["id"])), "")
        twice = next((w for w in share if share.count(w) > 1), None)
        if twice:
            return refuse(f"{twice} named twice")
        gone = next((w for w in share + [to] if w and w != "seat0" and not seat_called(w)), None)
        if gone:
            return refuse(f"no seat seat-hyprseat-{gone}")
        # what goes to a seat, or is shared without the main one, leaves the main seat
        if to or share and "seat0" not in share:
            loses = main_loses([id])
            if loses:
                return main_keeps(loses)
        other = next((c for c in shares if c != id and overlap(c, id)), None)
        if other:
            return refuse(f"{id} overlaps {other}, which is shared: unshare it first")
        if op == "share" and not share:
            shares.pop(id, None)
        elif op == "share" and id in shares:
            shares[id] = req["with"]
        else:
            shares.pop(id, None)
            for s in S["seats"]:
                for c in s["devices"]:
                    if c != id and overlap(c, id):
                        return refuse(f"{id} overlaps {c} of seat seat-hyprseat-{s['seat']}: unassign it first")
            held = next((s for s in S["seats"] if id in s["devices"]), None)
            if held and op == "assign" and held["seat"] == to:
                return ok
            if held:
                held["devices"].remove(id)
            if op == "share":
                shares[id] = req["with"]
            elif to:
                seat_called(to)["devices"].append(id)
            settle()
            for of, kind in ((held and held["seat"], "device-removed"), (to, "device-added")):
                if of and op == "assign":
                    notice(kind, who_at(of), seat=of, device=id, name=name)
        settle()
        for w in req.get("with", []):
            if w.removesuffix(":ro") != "seat0":
                notice("shared", who_at(w.removesuffix(":ro")), seat=w.removesuffix(":ro"), device=id, name=name,
                       readonly=w.endswith(":ro"))
        changed()
        return ok
    if op == "eject":
        id, user = req["device"], req.get("user") or me()
        if req.get("user") and not is_admin():
            return not_admin()
        m = next((m for m in S["media"] if m["device"] == id and any(d["user"] == user for d in m["doors"])), None)
        opened = S["open"].get((id, user))
        waiting = S.setdefault("ejecting", {})
        if (id, user) in waiting and not req.get("force"):
            return {**ok, "waiting": True, "open": opened}
        if not m:
            return refuse("nothing of it is mounted for you")
        if opened and not req.get("force"):
            if req.get("wait"):
                waiting[(id, user)] = me()
                notice("eject-request", user, device=id, name=device(id)["name"], by=me(),
                       files=sorted({os.path.basename(f["path"]) for f in opened if f["path"]}))
                return {**ok, "waiting": True, "open": opened}
            busy = [f"{f['program']} ({f['pid']})" for f in opened]
            return refuse(f"open in {', '.join(busy)}: close it, or eject with force", open=opened, busy=busy)
        waiting.pop((id, user), None)
        unplug = close_door(id, user, me())
        changed()
        return {**ok, "unplug": unplug}
    if op == "unlock":
        refused = drive_of(req["device"])
        if refused:
            return refused
        m = next((m for m in S["media"] if m["device"] == req["device"] and m.get("locked")), None)
        if not m:
            return refuse(f"nothing on {req['device']} is locked")
        if not req["passphrase"]:
            return refuse("the passphrase is empty")
        # the stand-in's own passphrase
        if req["passphrase"] != "prova":
            return refuse("wrong passphrase")
        if m.get("problem"):
            # what is in it does not open: now either
            inside = {"device": m["device"], "dev": "/dev/dm-0", "fstype": m["inside"], "label": "", "doors": [],
                      "problem": m["problem"]}
            return {**ok, "media": [inside]}
        m["sealed"] = {k: m.get(k) for k in ("locked", "fstype", "label", "dev", "used")}
        m.update({"locked": False, "fstype": "vfat", "label": "CRUZER", "dev": "/dev/dm-0", "used": 9_000_000_000})
        changed()
        return {**answer({"op": "media", "as": me()})}
    if op == "format":
        refused = drive_of(req["device"], only=True)
        if refused:
            return refused
        fs, id = req.get("fs", "exfat"), req["device"]
        label, wrong = label_for(fs, req.get("label", ""))
        if wrong:
            return refuse(wrong)
        disk, why = card(id)
        if why:
            return refuse(why)
        if req.get("disk", disk) != disk:
            return refuse("it was unplugged, or another one is in its place: nothing was erased")
        opened = [f"{f['program']} ({f['pid']})" for (d, _), files in S["open"].items() if d == id for f in files]
        if opened:
            return refuse(f"open in {', '.join(opened)}: close it first")
        # (a test may make it shorter meanwhile)
        began = time.monotonic()
        while time.monotonic() < began + S["formatting"]:
            pause(0.05)
        if card(id)[0] != disk:
            return {"ok": False, "error": {"kind": "failed", "message": "it was taken out, or its connection was lost, "
                                           "before it was ready: it is erased, format it again"}}
        m = next((m for m in S["media"] if m["device"] == id), None)
        if not m:
            m = {"device": id, "dev": "/dev/sdh1", "size": 32_000_000_000}
            S["media"].append(m)
        m.pop("sealed", None)
        m.update({"locked": False, "fstype": fs, "label": label, "used": 1_000_000, "ejected": []})
        changed()
        return ok
    if op == "mount":
        m = next((m for m in S["media"] if m["device"] == req["device"] and me() in m["ejected"]), None)
        if not m:
            return refuse("you did not eject anything of it")
        m["ejected"].remove(me())
        settle()
        if not any(d["user"] == me() for d in m["doors"]):
            return refuse("it is not yours to use any more")
        changed()
        return {**ok, "media": [m]}
    if op == "identify":
        if not is_admin():
            return not_admin()
        # after two seconds the first that somebody could press or move; or what a test says they did
        began = time.monotonic()
        while time.monotonic() < began + req.get("seconds", 20):
            pause(0.05)
            pool = [d for d in S["devices"] if d["present"] and d["selectable"] and not d["hub"]
                    and set(d["kinds"]) & {"keyboard", "pointer", "touchpad", "controller"} and not held_by(req.get("exclude", []), d["id"])
                    and (req.get("held") or (not d["seat"] and not d["shared"]))]
            if "pressed" in S:
                pressed, when = S["pressed"]
                d = next((d for d in pool if d["id"] == pressed and when > began), None)
            else:
                d = pool[0] if pool and time.monotonic() > began + 2 else None
            if d:
                kind = "pointer" if "pointer" in d["kinds"] else "keyboard" if "keyboard" in d["kinds"] else d["kinds"][0]
                return {**ok, "identified": {"device": d["id"], "name": d["name"], "kind": kind, "seat": d["seat"],
                                              "shared": d["shared"]}}
        return ok
    if op.startswith("setup-") and not is_admin():
        return not_admin()
    if op.startswith("setup-"):
        name = req["name"]
        u = next((u for u in S["setups"] if u["name"] == name), None)
        for n in (name if op == "setup-save" else None, req.get("rename")):
            if n is not None and (not n.strip() or len(n) > 40 or any(ord(c) < 32 for c in n)):
                return refuse(f'bad setup name "{n}"')
        if not u and op != "setup-save":
            return refuse(f'no setup "{name}"')
        if req.get("starts") == "login":
            # one of each admin's starts with their session
            for other in S["setups"]:
                if other["owner"] == me() and other["starts"] == "login" and other is not u:
                    other["starts"] = "manual"
    if op == "setup-apply":
        problems = []
        # a seat that differs by its screens or its person starts again, one not in it stops; a device
        # goes from one to another while they run
        want = {x["seat"]: x for x in u["seats"]}
        stays = lambda r: r["seat"] in want and same({**r, "devices": []}, {**want[r["seat"]], "devices": []})
        stops = [{"seat": r["seat"], **({"user": r["user"]} if r["user"] else {}), "again": r["seat"] in want}
                 for r in running() if not stays(r)]
        if req.get("plan"):
            return {**ok, "stops": stops}
        for s in stops:
            stop(s["seat"])
        run = running()
        for r in run:
            seat_called(r["seat"])["devices"] = list(want[r["seat"]]["devices"])
        for x in u["seats"]:
            if not any(r["seat"] == x["seat"] for r in run):
                r = answer({"op": "start", "as": me(), "takes": 0.3, **copy.deepcopy(x)})
                if not r["ok"]:
                    problems.append(f"starting {x['seat']}: {r['error']['message']}")
        S["shares"] = {x["device"]: x["with"] for x in u["shares"]}
        for a in S["audio"]:
            to = next((x["to"] for x in u["audio"] if x["output"] == a["output"]), None)
            holder = next((s["seat"] for s in S["seats"] if a["output"] in s["outputs"]), "seat0")
            a["to"], a["detached"] = to or holder, bool(to)
        changed()
        return {**ok, "problems": problems}
    if op == "setup-save":
        gone = next((x for x in req["seats"] if not seat_called(x)), None)
        if gone:
            return refuse(f"no seat {gone} runs")
        unshared = next((d for d in req.get("shares", []) if d not in S["shares"]), None)
        if unshared:
            return refuse(f"{unshared} is not shared")
        routed = {a["output"]: a["to"] for a in S["audio"] if a["detached"]}
        follows = next((o for o in req.get("audio", []) if o not in routed), None)
        if follows:
            return refuse(f"the audio of {follows} follows its monitor")
        new = {"name": name, "owner": me(), "starts": req["starts"],
               "seats": [r for r in running() if r["seat"] in req["seats"]],
               "shares": [{"device": d, "with": S["shares"][d]} for d in req.get("shares", [])],
               "audio": [{"output": o, "to": routed[o]} for o in req.get("audio", [])]}
        if u:
            S["setups"][S["setups"].index(u)] = new
        else:
            S["setups"].append(new)
        changed("setups")
        return {**ok, "setups": S["setups"]}
    if op == "setup-edit":
        if req.get("rename", name) != name and any(o["name"] == req["rename"] for o in S["setups"]):
            return refuse(f'a setup "{req["rename"]}" exists already')
        for what, key in (("seats", "seat"), ("shares", "device"), ("audio", "output")):
            other = next((w for w in req.get(what, []) if w not in [x[key] for x in u[what]]), None)
            if other:
                return refuse(f'{other} is not a {what.removesuffix("s")} of setup "{name}"')
        if req.get("seats") == []:
            return refuse("a setup needs a seat")
        for what, key in (("seats", "seat"), ("shares", "device"), ("audio", "output")):
            if what in req:
                u[what] = [x for x in u[what] if x[key] in req[what]]
        u.update(name=req.get("rename", name), starts=req.get("starts", u["starts"]))
        changed("setups")
        return {**ok, "setups": S["setups"]}
    if op == "setup-delete":
        S["setups"].remove(u)
        changed("setups")
        return {**ok, "setups": S["setups"]}
    if op == "recover":
        if not is_admin():
            return not_admin()
        if any(x["state"] == "starting" for x in S["seats"]):
            return refuse("a seat is starting: try again")
        return {**ok, "recovered": []}
    return {"ok": False, "error": {"kind": "protocol", "message": f"unknown op {op}"}}


# every socket there is, to go away with; the one a test asked it on, until it says back or ends
SOCKETS = set()
AWAY = [None]
BACK = threading.Event()


def hang_up(conn):
    """(closed while it is being read from, it would stay open to the other side)"""
    try:
        conn.shutdown(socket.SHUT_RDWR)
    except OSError:
        pass


def goes_away(asked):
    """The service stops: nobody reaches it, and whoever was connected is not any more."""
    AWAY[0] = asked
    os.unlink(sys.argv[1])
    WATCHERS.clear()
    for s in SOCKETS - {asked}:
        hang_up(s)


def serve(conn):
    SOCKETS.add(conn)
    try:
        while True:
            data = conn.recv(1 << 20)
            if not data:
                break
            req = json.loads(data)
            op = req.get("op")
            if op == "away":
                goes_away(conn)
            elif op == "back":
                AWAY[0] = None
                BACK.set()
            try:
                with LOCK:
                    resp = {"ok": True} if op in ("watch", "away", "back") else answer(req)
            except StartedOver:
                resp = refuse("the household started over")
            except Exception:
                # said in the log, and who asked does not wait for an answer
                traceback.print_exc()
                break
            conn.send(json.dumps(resp).encode())
            if op == "watch":
                WATCHERS.append(conn)
                # (it says nothing more: this waits for its end)
    except (OSError, ValueError):
        pass
    SOCKETS.discard(conn)
    conn.close()
    if AWAY[0] is conn:
        AWAY[0] = None
        BACK.set()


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
    # what the devices say is shared: the shares, from now on (see `settle`)
    S["shares"] = {d["id"]: d["shared"] for d in S["devices"] if d["shared"]}
    if os.environ.get("HYPRSEAT_SHOT_DESKTOP"):
        S["devices"] = [d for d in S["devices"] if not (d["removable"] == "fixed" and set(d["kinds"]) & {"keyboard", "touchpad"})]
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
    household()
    global START
    settle()
    START = copy.deepcopy((S, NUMBERS, COLOURS, LAYOUTS))
    fixtures()
    notices_later()
    while True:
        if os.path.exists(path):
            os.unlink(path)
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        srv.bind(path)
        srv.listen(16)
        SOCKETS.add(srv)
        while AWAY[0] is None:
            try:
                conn, _ = srv.accept()
            except OSError:
                break
            admit(conn)
        SOCKETS.discard(srv)
        srv.close()
        BACK.wait()
        BACK.clear()


if __name__ == "__main__":
    main()
