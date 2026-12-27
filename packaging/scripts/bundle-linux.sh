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
mkdir -p "$dir/bin"
install -m 755 "$binary" "$dir/bin/orbweave"
sh "$root/packaging/scripts/share-linux.sh" "$version" "$(date -u +%Y-%m-%d)" "$dir/bin/orbweave" "$dir/share"
install -m 644 "$root/LICENSE" "$root/README.md" "$dir/"
set --
if tar --version 2> /dev/null | grep -q "GNU tar"; then
  set -- --sort=name --owner=0 --group=0 --numeric-owner
fi
tar -C "$work" "$@" -czf "$out/$name.tar.gz" "$name"
install -m 755 "$binary" "$out/$name"
