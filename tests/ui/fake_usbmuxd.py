#!/usr/bin/env python3
"""usbmuxd for looking at the interface (tests/ui/shot.sh): one iPhone, with what an unpaired
computer is told by its lockdownd; trusted after a moment (it tells its name), then lost while
still plugged in, as the real one does when a pairing breaks. Usage: fake_usbmuxd.py <socket> <sysfs root>; it writes the
phone's busnum and devnum under <sysfs root>/bus/usb/devices/3-8, where the fake service has it."""
import os
import socket
import struct
import sys
import threading

sock_path, sysfs = sys.argv[1], sys.argv[2]
d = os.path.join(sysfs, "bus/usb/devices/3-8")
os.makedirs(d, exist_ok=True)
for k, v in {"busnum": "3", "devnum": "12", "idVendor": "05ac", "idProduct": "12a8"}.items():
    with open(os.path.join(d, k), "w") as f:
        f.write(v + "\n")

TRUSTED = threading.Event()
LOST = threading.Event()
PHONE = {"DeviceName": "iPhone di giulia", "ProductType": "iPhone16,1", "ProductVersion": "18.2", "DeviceClass": "iPhone"}


def plist(fields):
    body = "".join(f"<key>{k}</key>" + (f"<integer>{v}</integer>" if isinstance(v, int) else f"<string>{v}</string>")
                   for k, v in fields.items())
    return f'<?xml version="1.0"?><plist version="1.0"><dict>{body}</dict></plist>'


def read_exact(c, n):
    b = b""
    while len(b) < n:
        x = c.recv(n - len(b))
        if not x:
            raise EOFError
        b += x
    return b


def mux_reply(c, text):
    data = text.encode()
    c.sendall(struct.pack("<IIII", 16 + len(data), 1, 8, 0) + data)


def serve(c):
    try:
        ln, _, _, _ = struct.unpack("<IIII", read_exact(c, 16))
        req = read_exact(c, ln - 16).decode()
        if "<string>Listen</string>" in req:
            # news: the phone is there; trusted a moment later (it tells its name only then)
            mux_reply(c, plist({"MessageType": "Result", "Number": 0}))
            mux_reply(c, plist({"MessageType": "Attached", "DeviceID": 1}))
            threading.Event().wait(4)
            TRUSTED.set()
            mux_reply(c, plist({"MessageType": "Paired", "DeviceID": 1}))
            # then loses it, still plugged in, as usbmuxd does when a pairing breaks half way
            threading.Event().wait(4)
            LOST.set()
            mux_reply(c, plist({"MessageType": "Detached", "DeviceID": 1}))
            threading.Event().wait(3600)
        elif "ListDevices" in req and LOST.is_set():
            mux_reply(c, '<plist version="1.0"><dict><key>DeviceList</key><array/></dict></plist>')
        elif "ListDevices" in req:
            mux_reply(c, '<plist version="1.0"><dict><key>DeviceList</key><array><dict><key>DeviceID</key><integer>1</integer>'
                         '<key>MessageType</key><string>Attached</string><key>Properties</key><dict><key>ConnectionType</key>'
                         '<string>USB</string><key>LocationID</key><integer>196620</integer></dict></dict></array></dict></plist>')
        elif "Connect" in req:
            mux_reply(c, plist({"MessageType": "Result", "Number": 0}))
            while True:
                (n,) = struct.unpack(">I", read_exact(c, 4))
                r = read_exact(c, n).decode()
                if "QueryType" in r:
                    out = plist({"Type": "com.apple.mobile.lockdown"})
                else:
                    key = r.split("<key>Key</key><string>")[1].split("</string>")[0]
                    known = key in PHONE and (TRUSTED.is_set() or key != "DeviceName")
                    out = plist({"Key": key, "Value": PHONE[key]}) if known else plist({"Error": "MissingValue"})
                c.sendall(struct.pack(">I", len(out)) + out.encode())
    except (EOFError, OSError, IndexError):
        pass
    finally:
        c.close()


if os.path.exists(sock_path):
    os.unlink(sock_path)
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(sock_path)
srv.listen(8)
while True:
    conn, _ = srv.accept()
    threading.Thread(target=serve, args=(conn,), daemon=True).start()
