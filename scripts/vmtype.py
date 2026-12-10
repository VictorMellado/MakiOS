#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Type text into a libvirt VM (inside the makios container) with virsh send-key.

Usage: vmtype.py DOMAIN "text"      (\\n = Enter) — US keyboard layout (Linux console).
       Development/testing tool for "MakiOS en contenedor".
       vmtype.py DOMAIN --keys KEY_LEFTCTRL KEY_LEFTALT KEY_F2
"""
import subprocess
import sys
import time

BASE = {c: f"KEY_{c.upper()}" for c in "abcdefghijklmnopqrstuvwxyz"}
BASE.update({str(d): f"KEY_{d}" for d in range(10)})
BASE.update({" ": "KEY_SPACE", "\n": "KEY_ENTER", "-": "KEY_MINUS", "=": "KEY_EQUAL", "/": "KEY_SLASH",
             ".": "KEY_DOT", ",": "KEY_COMMA", ";": "KEY_SEMICOLON", "'": "KEY_APOSTROPHE", "\\": "KEY_BACKSLASH",
             "[": "KEY_LEFTBRACE", "]": "KEY_RIGHTBRACE", "`": "KEY_GRAVE", "\t": "KEY_TAB"})
SHIFTED = {"!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8", "(": "9", ")": "0",
           "_": "-", "+": "=", ":": ";", '"': "'", "<": ",", ">": ".", "?": "/", "|": "\\", "{": "[", "}": "]", "~": "`"}


def send(domain, keys):
    subprocess.run(["docker", "exec", "makios", "virsh", "-c", "qemu:///system", "send-key", domain, *keys],
                   check=True, stdout=subprocess.DEVNULL)
    time.sleep(0.05)


def main():
    domain = sys.argv[1]
    if sys.argv[2] == "--keys":
        send(domain, sys.argv[3:])
        return
    for ch in sys.argv[2].replace("\\n", "\n"):
        if ch in BASE:
            send(domain, [BASE[ch]])
        elif ch.isupper():
            send(domain, ["KEY_LEFTSHIFT", BASE[ch.lower()]])
        elif ch in SHIFTED:
            send(domain, ["KEY_LEFTSHIFT", BASE[SHIFTED[ch]]])
        else:
            raise SystemExit(f"unsupported character: {ch!r}")


if __name__ == "__main__":
    main()
