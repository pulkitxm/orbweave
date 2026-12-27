#!/bin/sh
set -eu

if [ "$#" -lt 1 ] || [ "$(id -u)" -ne 0 ] || [ ! -e /.dockerenv ]; then
  echo "usage: docker run --rm --network host -v \"\$PWD:/src:ro\" <image> sh /src/packaging/test/clean-install.sh <releases url> [older version]" >&2
  exit 2
fi
url=$1
older=${2:-}
source_dir=$(cd "$(dirname "$0")/../.." && pwd)
out=$(mktemp -d)

add() {
  if command -v apt-get > /dev/null; then
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "$@"
  elif command -v dnf > /dev/null; then
    dnf install -y -q "$@"
  else
    pacman -Syu --needed --noconfirm "$@"
  fi > "$out/packages.log" 2>&1 || { tail -n 20 "$out/packages.log" >&2; exit 1; }
}

person() {
  runuser -u person -- env HOME=/home/person ORBWEAVE_RELEASES_URL="$url" PATH="/home/person/.local/bin:$PATH" "$@"
}

if command -v apt-get > /dev/null; then
  add ca-certificates curl python3 util-linux
elif command -v dnf > /dev/null; then
  add curl gzip python3 tar util-linux
else
  add curl python util-linux
fi
useradd --create-home person
cd /home/person

person sh "$source_dir/site/static/install.sh" ${older:+--version "$older"} | tee "$out/install.log"
packages=$(sed -n -e 's/^Install them with: sudo apt install //p' -e 's/^Install them with: sudo dnf install //p' \
  -e 's/^Install them with: sudo pacman -S --needed //p' "$out/install.log")
[ -n "$packages" ] || { echo "clean-install: the script did not say which packages are missing" >&2; exit 1; }
add $packages
if command -v dnf > /dev/null; then
  add xorg-x11-server-Xvfb
elif command -v pacman > /dev/null; then
  add xorg-server-xvfb
else
  add xvfb
fi

person orbweave --version
person sh "$source_dir/packaging/test/opens-a-page.sh" orbweave
if [ -n "$older" ]; then
  person sh "$source_dir/site/static/install.sh" > /dev/null
  person orbweave --version | tee "$out/version"
  if grep -qF "orbweave $older" "$out/version"; then
    echo "clean-install: the upgrade kept $older" >&2
    exit 1
  fi
  person sh "$source_dir/packaging/test/opens-a-page.sh" orbweave
fi
person sh "$source_dir/site/static/install.sh" --uninstall
find /home/person /opt /usr/local -name '*orbweave*' ! -path '/home/person/.local/share/orbweave' ! -path '/home/person/.local/share/orbweave/*' > "$out/left"
find /home/person/.local/share/orbweave/bin >> "$out/left" 2> /dev/null || true
if [ -s "$out/left" ]; then
  echo "clean-install: removing orbweave left this behind:" >&2
  cat "$out/left" >&2
  exit 1
fi
. /etc/os-release
echo "clean-install: passed on $PRETTY_NAME"
