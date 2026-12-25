import fcntl
import json
import os
import pty
import select
import struct
import sys
import termios
import time

binary, url, mode = sys.argv[1], sys.argv[2], sys.argv[3]
pid, fd = pty.fork()
if pid == 0:
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 800, 600))
    os.execv(binary, [binary, "term", url, "--mode", mode, "--no-launch"])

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


if mode == "kitty":
    step("first frame", b"\x1b_Ga=T,f=100")
    steps.append({"name": "title", "ok": wait_for(b"Term fixture")})
    step("click", b"clicked", b"\x1b[<0;50;20M\x1b[<0;50;20m", resend=True)
    step("type", b"typed abc", b"abc")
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
