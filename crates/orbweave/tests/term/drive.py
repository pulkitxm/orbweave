import fcntl
import json
import os
import pty
import re
import select
import struct
import sys
import termios
import time

binary, url, mode = sys.argv[1], sys.argv[2], sys.argv[3]
COLS, ROWS, CELL_WIDTH, CELL_HEIGHT = 100, 30, 8, 20
IMAGES = {
    "kitty": re.compile(rb"\x1b_Ga=T,f=100,[^;]*?c=(\d+),r=(\d+)"),
    "iterm": re.compile(rb"\x1b\]1337;File=inline=1;width=(\d+);height=(\d+)"),
    "sixel": re.compile(rb'\x1bP0;1;0q"1;1;(\d+);(\d+)#0;2;'),
}
ATTRIBUTES = b"\x1b[?62;4;22c"
detect = mode == "detect-sixel"
if detect:
    mode = "sixel"
pid, fd = pty.fork()
if pid == 0:
    size = (0, 0) if detect else (COLS * CELL_WIDTH, ROWS * CELL_HEIGHT)
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, *size))
    os.environ["TERM"] = "xterm-256color"
    for name in ("KITTY_WINDOW_ID", "TERM_PROGRAM"):
        os.environ.pop(name, None)
    os.execv(binary, [binary, "term", url, "--no-launch"] + ([] if detect else ["--mode", mode]))

seen = b""
steps = []


def wait_for(needle, limit=45):
    global seen
    deadline = time.time() + limit
    while time.time() < deadline:
        ready, _, _ = select.select([fd], [], [], 0.2)
        if ready:
            try:
                chunk = os.read(fd, 1 << 16)
            except OSError:
                return False
            if not chunk:
                return False
            seen += chunk
            if needle in seen:
                return True
    return False


def settle(seconds):
    deadline = time.time() + seconds
    while time.time() < deadline:
        if select.select([fd], [], [], 0.1)[0]:
            os.read(fd, 1 << 16)


def step(name, needle, send=None, resend=False):
    global seen
    seen = b""
    if send is not None:
        os.write(fd, send)
    ok = wait_for(needle, 5 if resend else 45)
    tries = 1
    while resend and not ok and tries < 9:
        os.write(fd, send)
        tries += 1
        ok = wait_for(needle, 5)
    steps.append({"name": name, "ok": ok, "tries": tries})


def image_cells():
    unit = (CELL_WIDTH, CELL_HEIGHT) if mode == "sixel" else (1, 1)
    return [(int(width) // unit[0], int(height) // unit[1]) for width, height in IMAGES[mode].findall(seen)]


def expect_cells(name, matches):
    cells = image_cells()
    steps.append({"name": name, "ok": bool(cells) and matches(cells), "cells": cells})


if detect:
    step("asks for attributes", b"\x1b[c")
    os.write(fd, b"\x1b[6;%d;%dt" % (CELL_HEIGHT, CELL_WIDTH) + ATTRIBUTES)
if mode in IMAGES:
    steps.append({"name": "title", "ok": wait_for(b"Term fixture")})
    expect_cells("full page first", lambda cells: cells[0] == (COLS, ROWS - 1))
    step("click", b"clicked", b"\x1b[<0;50;20M\x1b[<0;50;20m", resend=True)
    settle(1.5)
    step("type", b"typed abc", b"abc")
    expect_cells("typing sends part of the page", lambda cells: any(cols * rows < COLS * (ROWS - 1) / 2 for cols, rows in cells))
else:
    step("page text", b"Fixture home")
    step("address", b"Open: ", b"\x0c")
    step("navigate", b"# next", b"/page/next\r".replace(b"/page/next", url.rsplit("/", 1)[0].encode() + b"/page/next"))
os.write(fd, b"\x11")
deadline = time.time() + 20
code = None
while time.time() < deadline:
    done, status = os.waitpid(pid, os.WNOHANG)
    if done:
        code = os.waitstatus_to_exitcode(status)
        break
    try:
        select.select([fd], [], [], 0.2)
        os.read(fd, 1 << 16)
    except OSError:
        pass
print(json.dumps({"steps": steps, "exit": code}))
