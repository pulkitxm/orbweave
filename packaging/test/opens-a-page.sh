#!/bin/sh
set -eu

[ "$#" -gt 0 ] || { echo "usage: opens-a-page.sh <orbweave command>" >&2; exit 2; }
work="$(mktemp -d)"
port="${ORBWEAVE_FIXTURE_PORT:-18766}"
browser=""
fixture=""

cleanup() {
  status=$?
  [ "$status" -eq 0 ] || tail -n 80 "$work/browser.log" >&2 || true
  for process in $browser $fixture; do
    kill "$process" 2> /dev/null || true
  done
  rm -rf "$work" 2> /dev/null || true
  exit "$status"
}
trap cleanup EXIT

python=""
for candidate in python3 python; do
  if "$candidate" -I -c "import http.server" > /dev/null 2>&1; then
    python=$candidate
    break
  fi
done
[ -n "$python" ] || { echo "opens-a-page: needs Python 3 to serve the page" >&2; exit 1; }

mkdir "$work/site"
cat > "$work/site/index.html" << 'HTML'
<!doctype html>
<html><head><meta charset="utf-8"><title>fixture</title></head>
<body><p id="late">waiting</p>
<script>setTimeout(() => { document.getElementById("late").textContent = "scripts ran"; }, 200);</script>
</body></html>
HTML
"$python" -I -m http.server "$port" --bind 127.0.0.1 --directory "$work/site" > "$work/fixture.log" 2>&1 &
fixture=$!

"$@" serve --headless > "$work/browser.log" 2>&1 &
browser=$!

ready=""
for _ in $(seq 1 90); do
  if "$@" --no-launch doctor > /dev/null 2>&1; then
    ready=yes
    break
  fi
  kill -0 "$browser" 2> /dev/null || { echo "opens-a-page: the browser exited before it was ready" >&2; exit 1; }
  sleep 1
done
[ -n "$ready" ] || { echo "opens-a-page: the browser was not ready after 90 seconds" >&2; exit 1; }

"$@" tab open "http://127.0.0.1:$port/index.html"
said=""
for _ in $(seq 1 20); do
  said="$("$@" text css:#late || true)"
  [ "$said" = "scripts ran" ] && break
  sleep 0.5
done
echo "opens-a-page: the page says \"$said\""
[ "$said" = "scripts ran" ]
echo "opens-a-page: passed"
