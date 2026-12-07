#!/usr/bin/env python3
"""Sends keystrokes to the X display in $DISPLAY through XTEST: xkey.py alt+v F8 ctrl+backslash.

Used by scripts/gui.sh instead of `xdotool key`, which (in 3.2016 builds) adds Alt to the
function keys under Xvfb's default keymap, so F8 arrives as alt-f8. Each argument is
modifiers and a key joined by `+`, with X keysym names for keys (F8, Return, Down, v) and
ctrl, alt, shift, or super for modifiers.
"""

import ctypes
import ctypes.util
import sys
import time

MODIFIERS = {"ctrl": "Control_L", "alt": "Alt_L", "shift": "Shift_L", "super": "Super_L"}


def main(keys):
    x11 = ctypes.cdll.LoadLibrary(ctypes.util.find_library("X11") or "libX11.so.6")
    xtst = ctypes.cdll.LoadLibrary(ctypes.util.find_library("Xtst") or "libXtst.so.6")
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XStringToKeysym.restype = ctypes.c_ulong
    x11.XStringToKeysym.argtypes = [ctypes.c_char_p]
    x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    x11.XFlush.argtypes = [ctypes.c_void_p]
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]

    display = x11.XOpenDisplay(None)
    if not display:
        sys.exit("xkey: cannot open the display")

    def code(name):
        sym = x11.XStringToKeysym(name.encode())
        keycode = x11.XKeysymToKeycode(display, sym) if sym else 0
        if not keycode:
            sys.exit(f"xkey: no key {name}")
        return keycode

    def send(keycode, down):
        xtst.XTestFakeKeyEvent(display, keycode, down, 0)
        x11.XFlush(display)
        time.sleep(0.02)

    for stroke in keys:
        *mods, key = stroke.split("+")
        held = [code(MODIFIERS.get(m.lower(), m)) for m in mods]
        main_key = code(key)
        for keycode in held:
            send(keycode, True)
        send(main_key, True)
        send(main_key, False)
        for keycode in reversed(held):
            send(keycode, False)
        time.sleep(0.05)
    x11.XCloseDisplay(display)


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    main(sys.argv[1:])
