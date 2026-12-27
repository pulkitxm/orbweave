#!/bin/sh
set -eu

image="${1:?usage: container-e2e.sh <image>}"
name="orbweave-e2e-$$"
work="$(mktemp -d)"
port=18765

cleanup() {
  status=$?
  if [ "$status" -ne 0 ]; then
    docker logs "$name" 2>&1 | tail -n 80 || true
  fi
  docker rm -f "$name" > /dev/null 2>&1 || true
  [ -n "${fixture:-}" ] && kill "$fixture" 2> /dev/null || true
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT

mkdir -p "$work/site"
cat > "$work/site/index.html" << 'HTML'
<!doctype html>
<html><head><meta charset="utf-8"><title>container fixture</title></head>
<body><h1 id="greeting">hello from the host</h1><p id="late">waiting</p>
<script>setTimeout(() => { document.getElementById("late").textContent = "scripts ran"; }, 200);</script>
</body></html>
HTML
python3 -m http.server "$port" --bind 127.0.0.1 --directory "$work/site" > "$work/fixture.log" 2>&1 &
fixture=$!

docker run -d --name "$name" --health-interval 2s --network host --shm-size=512m -e ORBWEAVE_DATA_DIR=/data/e2e "$image" serve --headless > /dev/null

endpoint=""
for _ in $(seq 1 90); do
  endpoint="$(docker exec "$name" cat /data/e2e/run/endpoint.json 2> /dev/null || true)"
  [ -n "$endpoint" ] && break
  if [ "$(docker inspect --format '{{.State.Running}}' "$name")" != true ]; then
    echo "container-e2e: the browser exited before it was ready" >&2
    exit 1
  fi
  sleep 1
done
[ -n "$endpoint" ] || { echo "container-e2e: no endpoint.json after 90 seconds" >&2; exit 1; }

base="$(printf '%s' "$endpoint" | jq -r .http)"
token="$(docker exec "$name" cat /data/e2e/run/token)"
echo "container-e2e: browser is serving HTTP at $base"

ready="$(curl -fsS "$base/readyz")"
echo "container-e2e: readyz $ready"
[ "$(printf '%s' "$ready" | jq -r .ready)" = true ]

health=""
for _ in $(seq 1 30); do
  health="$(docker inspect --format '{{.State.Health.Status}}' "$name")"
  [ "$health" = healthy ] && break
  sleep 1
done
echo "container-e2e: docker calls the container $health"
[ "$health" = healthy ]

call() {
  curl -fsS -X POST -H "Authorization: Bearer $token" -H "Content-Type: application/json" -H "X-Orbweave-Agent: container-e2e" \
    -d "$2" "$base/api/v1/commands/$1"
}

opened="$(call tab.open "{\"url\": \"http://127.0.0.1:$port/index.html\"}")"
tab="$(printf '%s' "$opened" | jq -r .tab)"
title="$(printf '%s' "$opened" | jq -r .title)"
echo "container-e2e: tab.open gave tab $tab titled \"$title\""
[ "$title" = "container fixture" ]

greeting="$(call text "{\"tab\": \"$tab\", \"target\": \"css:#greeting\"}" | jq -r .text)"
echo "container-e2e: text #greeting is \"$greeting\""
[ "$greeting" = "hello from the host" ]

late=""
for _ in $(seq 1 20); do
  late="$(call text "{\"tab\": \"$tab\", \"target\": \"css:#late\"}" | jq -r .text)"
  [ "$late" = "scripts ran" ] && break
  sleep 0.5
done
echo "container-e2e: text #late is \"$late\""
[ "$late" = "scripts ran" ]

shot="$(call screenshot "{\"tab\": \"$tab\", \"format\": \"png\"}")"
width="$(printf '%s' "$shot" | jq -r .width)"
echo "container-e2e: screenshot is $width pixels wide"
[ "$width" -gt 0 ]

call tab.close "{\"tab\": \"$tab\"}" > /dev/null
echo "container-e2e: tab.close ok"
echo "container-e2e: passed"
