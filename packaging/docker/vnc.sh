#!/bin/sh
set -eu

if [ -z "${ORBWEAVE_VNC_PASSWORD:-}" ]; then
  echo "orbweave-vnc: set ORBWEAVE_VNC_PASSWORD to the password for the web viewer, for example -e ORBWEAVE_VNC_PASSWORD=\"\$(openssl rand -hex 12)\"" >&2
  exit 2
fi

state="${XDG_CACHE_HOME:-/tmp}/vnc"
mkdir -p "$state"
chmod 700 "$state"
x11vnc -storepasswd "$ORBWEAVE_VNC_PASSWORD" "$state/passwd" > /dev/null 2>&1
unset ORBWEAVE_VNC_PASSWORD

Xvfb "${DISPLAY:-:0}" -screen 0 "${ORBWEAVE_VNC_GEOMETRY:-1440x900}x24" -nolisten tcp &
for _ in $(seq 1 50); do
  [ -e "/tmp/.X11-unix/X${DISPLAY#:}" ] && break
  sleep 0.1
done
x11vnc -display "${DISPLAY:-:0}" -rfbauth "$state/passwd" -rfbport 5900 -localhost -viewonly -shared -forever -quiet -bg -o "$state/x11vnc.log"
websockify --web /usr/share/novnc 6080 127.0.0.1:5900 > "$state/websockify.log" 2>&1 &

exec /usr/local/bin/orbweave "$@"
