import argparse
import fcntl
import http.server
import json
import os
import pty
import re
import select
import signal
import statistics
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time

SIZES = {"small": (80, 24, 8, 16), "large": (200, 60, 8, 16), "dense": (200, 60, 16, 32)}
IMAGE = re.compile(rb"\x1b\[H|\x1b\[\d+;1H[^\x1b]|\x1b_G[^;\x1b]*a=[Tp]|\x1b\]1337;File=|\x1bP[0-9;]*q|\x1b\[\d*S|\x1b\[K")
STATUS = b"\x1b[7m"
TICK = os.sysconf("SC_CLK_TCK")
FRAME_GAP = 0.004

STYLE = "<style>body{margin:0;font:16px/20px monospace;background:#fafafa}p{margin:0 0 12px;padding:0 24px}b{color:#2457a0}</style>"
WORDS = "amber birch cedar delta ember fjord grove harbor island jasper kelp lagoon meadow north orchard pine quartz river".split()


def long_page():
    rows = []
    for index in range(1500):
        words = " ".join(WORDS[(index * 7 + at * (index % 5 + 3)) % len(WORDS)] for at in range(26))
        rows.append(f"<p><b>{index}</b> {words}</p>")
    return f"<!doctype html><title>Long</title>{STYLE}{''.join(rows)}"


PAGES = {
    "/long": long_page(),
    "/keys": f"<!doctype html><title>Keys</title>{STYLE}{long_page()[-60000:]}<div id=k style='position:fixed;left:64px;top:64px;width:160px;height:32px;background:#c00'></div>"
    "<script>let n=0;const flip=()=>{n++;k.style.background=n%2?'#0a0':'#c00';k.textContent=n};onkeydown=flip;onmousedown=flip</script>",
    "/video": f"<!doctype html><title>Video</title>{STYLE}<p>clip</p><canvas id=c width=640 height=360></canvas><script>const x=c.getContext('2d');let t=0;"
    "function f(){t++;for(let i=0;i<16;i++)for(let j=0;j<9;j++){x.fillStyle=`hsl(${(i*20+j*30+t*4)%360} 70% ${40+(i+j)%5*5}%)`;x.fillRect(i*40,j*40,40,40)}requestAnimationFrame(f)}f()</script>",
}


class Pages(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = PAGES.get(self.path, "").encode()
        self.send_response(200 if body else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def cpu_of(pid):
    try:
        with open(f"/proc/{pid}/stat") as stat:
            fields = stat.read().rsplit(")", 1)[1].split()
        return int(fields[1]), sum(int(value) for value in fields[11:15])
    except (OSError, IndexError):
        return 0, 0


def tree_cpu(root):
    parents, spent = {}, {}
    for name in os.listdir("/proc"):
        if name.isdigit():
            parents[int(name)], spent[int(name)] = cpu_of(name)
    total, queue = 0, [root]
    while queue:
        pid = queue.pop()
        total += spent.get(pid, 0)
        queue.extend(child for child, parent in parents.items() if parent == pid)
    return total


class Terminal:
    def __init__(self, binary, url, mode, size, env, rate=0):
        cols, rows, width, height = SIZES[size]
        self.cell, self.rate, self.log, self.tail, self.closed = (width, height), rate, [], b"", False
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, cols * width, rows * height))
            os.environ.update(env, TERM="xterm-256color")
            os.execv(binary, [binary, "term", url, "--no-launch", "--mode", mode])
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        while True:
            try:
                chunk = os.read(self.fd, min(1 << 16, self.rate // 50) if self.rate else 1 << 16)
            except OSError:
                chunk = b""
            if not chunk:
                self.closed = True
                return
            if self.rate:
                time.sleep(len(chunk) / self.rate)
            self.log.append((time.perf_counter(), chunk))
            window = self.tail + chunk
            for query, reply in ((b"\x1b[5n", b"\x1b[0n"), (b"\x1b[c", b"\x1b[?62;4;22c"), (b"\x1b[16t", b"\x1b[6;%d;%dt" % self.cell[::-1])):
                for _ in range(window.count(query) - self.tail.count(query)):
                    os.write(self.fd, reply)
            self.tail = window[-8:]

    def send(self, data):
        os.write(self.fd, data)
        return time.perf_counter()

    def quiet(self, gap, limit=15):
        deadline = time.perf_counter() + limit
        while time.perf_counter() < deadline and not self.closed:
            if self.log and time.perf_counter() - self.log[-1][0] > gap:
                return
            time.sleep(0.01)

    def updates(self, start):
        frames, last = [], 0
        for at, chunk in self.log[start:]:
            if at - last > FRAME_GAP and IMAGE.search(chunk.replace(STATUS, b"")):
                frames.append(at)
            last = at
        return frames

    def first_update(self, start, sent, limit=5):
        deadline = sent + limit
        while time.perf_counter() < deadline:
            for at, chunk in self.log[start:]:
                if IMAGE.search(chunk):
                    return (at - sent) * 1000
            time.sleep(0.0005)
        return None

    def bytes(self, start):
        return sum(len(chunk) for _, chunk in self.log[start:])

    def stop(self):
        try:
            os.write(self.fd, b"\x11")
        except OSError:
            pass
        deadline = time.time() + 5
        while time.time() < deadline:
            if os.waitpid(self.pid, os.WNOHANG)[0]:
                return
            time.sleep(0.02)
        os.kill(self.pid, signal.SIGKILL)
        os.waitpid(self.pid, 0)


def during(terminal, browser, seconds, work=None, pause=0.05):
    start, client, engine, began = len(terminal.log), cpu_of(terminal.pid)[1], tree_cpu(browser), time.perf_counter()
    ended = began + seconds
    while time.perf_counter() < ended:
        if work:
            work()
        time.sleep(pause)
    spent = time.perf_counter() - began
    return start, {
        "fps": round(len(terminal.updates(start)) / spent, 1),
        "kB/s": round(terminal.bytes(start) / spent / 1000, 1),
        "client%": round((cpu_of(terminal.pid)[1] - client) * 100 / TICK / spent, 1),
        "browser%": round((tree_cpu(browser) - engine) * 100 / TICK / spent, 1),
    }


def middle(values):
    known = sorted(value for value in values if value is not None)
    return [round(statistics.median(known), 1), round(known[-1], 1)] if known else None


def measure(options, base, mode, size, env, browser):
    report = {"mode": mode, "size": size}
    tests = options.tests.split(",")

    def on(path):
        terminal = Terminal(options.binary, base + path, mode, size, env, options.rate)
        terminal.quiet(0.5)
        return terminal

    if "key" in tests or "idle" in tests:
        terminal = on("/keys")
        if "key" in tests:
            for name, press in (("key ms", b"\x1b[B" if mode == "text" else b"x"), ("click ms", b"\x1b[<0;40;12M\x1b[<0;40;12m"))[: 1 if mode == "text" else 2]:
                spans = []
                for turn in range(options.presses):
                    time.sleep(0.05 + 0.07 * (turn % 6))
                    start = len(terminal.log)
                    spans.append(terminal.first_update(start, terminal.send(press)))
                    terminal.quiet(0.1)
                report[name] = middle(spans)
        if "idle" in tests:
            time.sleep(6)
            report["idle"] = during(terminal, browser, options.seconds)[1]
        terminal.stop()
    if "scroll" in tests:
        terminal = on("/long")
        start, report["scroll"] = during(terminal, browser, options.seconds, lambda: terminal.send(b"\x1b[<65;40;12M"), 1 / options.turns)
        ended = time.perf_counter()
        terminal.quiet(0.6)
        report["scroll"]["lag ms"] = round((max(terminal.updates(start), default=ended) - ended) * 1000)
        terminal.stop()
    if "video" in tests:
        terminal = on("/video")
        time.sleep(1)
        report["video"] = during(terminal, browser, options.seconds)[1]
        terminal.stop()
    print(json.dumps(report), flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--modes", default="kitty,iterm,sixel,text")
    parser.add_argument("--sizes", default="small,large,dense")
    parser.add_argument("--tests", default="key,idle,scroll,video")
    parser.add_argument("--seconds", type=float, default=2.5)
    parser.add_argument("--presses", type=int, default=10)
    parser.add_argument("--turns", type=float, default=15)
    parser.add_argument("--rate", type=int, default=0)
    options = parser.parse_args()
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    with tempfile.TemporaryDirectory(prefix="ow-measure-") as data:
        env = {"ORBWEAVE_DATA_DIR": data, "ORBWEAVE_HIDDEN": "1", "ORBWEAVE_FILTER_DOWNLOADS": "off"}
        for marker in ("CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "ORBWEAVE_AGENT", "KITTY_WINDOW_ID", "TERM_PROGRAM", "TMUX", "STY"):
            os.environ.pop(marker, None)
        browser = subprocess.Popen([options.binary], env={**os.environ, **env}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            while not os.path.exists(f"{data}/run/endpoint.json"):
                if browser.poll() is not None:
                    sys.exit("the browser did not start")
                time.sleep(0.05)
            for size in options.sizes.split(","):
                for mode in options.modes.split(","):
                    measure(options, base, mode, size, env, browser.pid)
        finally:
            browser.terminate()
            browser.wait()


main()
