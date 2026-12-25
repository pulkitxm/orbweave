#!/bin/sh
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
svg="$root/site/static/favicon.svg"
out="$root/packaging"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
inner=$(sed -e 's/^<svg[^>]*>//' -e 's/<\/svg>$//' "$svg")
printf '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024"><svg x="100" y="100" width="824" height="824" viewBox="0 0 64 64">%s</svg></svg>\n' "$inner" > "$work/inset.svg"
render() {
  sips -s format png -z "$3" "$3" "$1" --out "$2" > /dev/null 2>&1 || test -s "$2"
}
mkdir -p "$work/AppIcon.iconset"
for size in 16 32 128 256 512; do
  render "$work/inset.svg" "$work/AppIcon.iconset/icon_${size}x${size}.png" "$size"
  render "$work/inset.svg" "$work/AppIcon.iconset/icon_${size}x${size}@2x.png" $((size * 2))
done
iconutil -c icns "$work/AppIcon.iconset" -o "$out/macos/AppIcon.icns"
for size in 16 32 48 64 128 256 512; do
  render "$svg" "$out/icons/$size.png" "$size"
done
node "$out/scripts/ico.mjs" "$out/windows/orbweave.ico" "$out/icons/16.png" "$out/icons/32.png" "$out/icons/48.png" "$out/icons/256.png"
