#!/usr/bin/env python3
"""The programs that the interface starts and that would reach whoever runs the tests: their screen
lock, their compositor, their browser, their notifications, their units. In a session of shot.sh
these come before them, one under each name: they write down what they were asked, where the
stand-in service does (a line of JSON in $XDG_RUNTIME_DIR/asked), and touch nothing.

`household-hyprctl` is the desktop of the household's main seat, as the bridge asks it
(HYPRSEAT_HYPRCTL): lending a screen and taking it back change what the stand-in service says.
`household-app <name>` is what an app of the launcher (tests/ui/apps) starts."""

import json
import os
import re
import socket
import sys
import time
from pathlib import Path

RUN = Path(os.environ["XDG_RUNTIME_DIR"])
PANEL = "hyprseat-panel.service"


def asked(op, **fields):
    with open(RUN / "asked", "a") as f:
        f.write(json.dumps({"op": op, **fields}) + "\n")


def hyprlock(*_):
    asked("lock")


def loginctl(*words):
    """Nothing asks it while there is a hyprlock."""
    asked("loginctl", words=words)
    return 1


def systemctl(*words):
    """The panel's unit, as enabled as it was last asked to be."""
    off = RUN / "panel-disabled"
    if words == ("--user", "is-enabled", PANEL):
        print("disabled" if off.exists() else "enabled")
        return int(off.exists())
    asked("systemctl", words=words)
    if words == ("--user", "enable", PANEL):
        off.unlink(missing_ok=True)
    elif words == ("--user", "disable", PANEL):
        off.touch()
    else:
        return 1
    return 0


def notify_send(*words):
    """Stays while it has something to choose, as the real one does: until $XDG_RUNTIME_DIR/chosen-<its
    pid> says what (Ui.choose), or its time is up."""
    options = dict(w[2:].split("=", 1) for w in words[:words.index("--")])
    title, body = (*words[words.index("--") + 1:], "")[:2]
    choice, _, label = options.get("action", "").partition("=")
    asked("notify", title=title, body=body, urgency=options["urgency"], choice=label or None, pid=os.getpid())
    if (RUN / "no-notifications").exists():
        return 1  # nothing in this desktop shows them, a test says
    said, until = RUN / f"chosen-{os.getpid()}", time.monotonic() + int(options.get("expire-time", 5000)) / 1000
    while choice and time.monotonic() < until:
        if said.exists():
            print(choice)
            return 0
        time.sleep(0.05)


def busctl(*words):
    """What the desktop's notification daemon can do: it reads a body as markup, unless a test says not."""
    asked("busctl", method=words[-1])
    print('as 2 "actions" "body"' if (RUN / "plain-notifications").exists() else 'as 3 "actions" "body" "body-markup"')


def xdg_open(what):
    asked("open", what=what)


def xdg_terminal_exec(*command):
    asked("terminal", command=command)


def household_app(name):
    asked("app", name=name)


def service(**request):
    with socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET) as s:
        s.connect(os.environ["HYPRSEAT_SOCKET"])
        s.send(json.dumps(request).encode())
        return json.loads(s.recv(1 << 20))


def household_hyprctl(*words):
    screens = {o["name"]: o["enabled"] and not o["seat"] for o in service(op="outputs")["outputs"] if o["connected"]}
    if words[:2] == ("-j", "monitors"):
        print(json.dumps([{"name": name, "width": 1920, "height": 1080, "refreshRate": 60.0, "x": 1920 * i, "y": 0,
                           "disabled": not on} for i, (name, on) in enumerate(screens.items())]))
    elif words[:2] == ("-j", "workspaces"):
        print("[]")
    elif words[0] == "eval":
        for output, lent in re.findall(r'output = "([^"]+)", leasable = (true|false)', words[1]):
            # (first it is asked whether it knows the words, with a rule that changes nothing)
            if screens[output] == (lent == "true"):
                asked("lend" if lent == "true" else "reclaim", output=output)
                service(op="desktop", output=output, on=lent == "false")
        print("ok")
    elif words[0] == "dispatch":
        if "exit" in words[1]:
            asked("sign-out")
        print("ok")


if __name__ == "__main__":
    name = os.path.basename(sys.argv[0]).replace("-", "_")
    sys.exit(globals()[name](*sys.argv[1:]))
