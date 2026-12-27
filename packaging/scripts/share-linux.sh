#!/bin/sh
set -eu
if [ "$#" -ne 4 ]; then
  echo "usage: share-linux.sh <version> <date> <binary> <share folder>" >&2
  exit 2
fi
version=$1
date=$2
binary=$3
share=$4
case "$binary" in
  */*) ;;
  *) binary="./$binary" ;;
esac
root=$(cd "$(dirname "$0")/../.." && pwd)
id=page.pulkit.orbweave
icons="$share/icons/hicolor"
umask 022

mkdir -p "$share/applications" "$share/metainfo" "$share/man/man1" "$icons/scalable/apps"
install -m 644 "$root/packaging/linux/$id.desktop" "$share/applications/$id.desktop"
sed -e "s/@VERSION@/$version/g" -e "s/@DATE@/$date/g" "$root/packaging/linux/$id.metainfo.xml" > "$share/metainfo/$id.metainfo.xml"
for size in 16 32 48 64 128 256 512; do
  mkdir -p "$icons/${size}x${size}/apps"
  install -m 644 "$root/packaging/icons/$size.png" "$icons/${size}x${size}/apps/$id.png"
done
install -m 644 "$root/site/static/favicon.svg" "$icons/scalable/apps/$id.svg"
gzip -9n < "$root/packaging/linux/orbweave.1" > "$share/man/man1/orbweave.1.gz"

help=$("$binary" --help)
case "$help" in
  *" completions "*)
    mkdir -p "$share/bash-completion/completions" "$share/zsh/site-functions" "$share/fish/vendor_completions.d"
    "$binary" completions bash > "$share/bash-completion/completions/orbweave"
    "$binary" completions zsh > "$share/zsh/site-functions/_orbweave"
    "$binary" completions fish > "$share/fish/vendor_completions.d/orbweave.fish"
    ;;
  *) echo "share-linux: $binary has no completions command, leaving completions out" >&2 ;;
esac
