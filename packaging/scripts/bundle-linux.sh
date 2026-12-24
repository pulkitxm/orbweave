#!/bin/sh
set -eu
if [ "$#" -ne 4 ]; then
  echo "usage: bundle-linux.sh <version> <linux-x64|linux-arm64> <binary> <out dir>" >&2
  exit 2
fi
version=$1
target=$2
binary=$3
out=$4
case "$target" in
  linux-x64 | linux-arm64) ;;
  *) echo "unknown target $target" >&2; exit 2 ;;
esac
root=$(cd "$(dirname "$0")/../.." && pwd)
name="orbweave-$version-$target"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"
dir="$work/$name"
mkdir -p "$dir/bin" "$dir/share/applications" "$dir/share/metainfo" "$dir/share/icons/hicolor/scalable/apps"
install -m 755 "$binary" "$dir/bin/orbweave"
install -m 644 "$root/packaging/linux/page.pulkit.orbweave.desktop" "$dir/share/applications/"
sed -e "s/@VERSION@/$version/g" -e "s/@DATE@/$(date -u +%Y-%m-%d)/g" "$root/packaging/linux/page.pulkit.orbweave.metainfo.xml" > "$dir/share/metainfo/page.pulkit.orbweave.metainfo.xml"
for size in 16 32 48 64 128 256 512; do
  mkdir -p "$dir/share/icons/hicolor/${size}x${size}/apps"
  install -m 644 "$root/packaging/icons/$size.png" "$dir/share/icons/hicolor/${size}x${size}/apps/page.pulkit.orbweave.png"
done
install -m 644 "$root/site/static/favicon.svg" "$dir/share/icons/hicolor/scalable/apps/page.pulkit.orbweave.svg"
install -m 644 "$root/LICENSE" "$root/README.md" "$dir/"
tar -C "$work" -czf "$out/$name.tar.gz" "$name"
install -m 755 "$binary" "$out/$name"
