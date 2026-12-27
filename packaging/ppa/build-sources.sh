#!/bin/sh
set -eu

if [ "$#" -lt 2 ]; then
  echo "usage: build-sources.sh <version> <out dir> [series...]" >&2
  exit 2
fi
version=$1
out=$2
shift 2

for tool in cargo dpkg-buildpackage git node tar xz; do
  command -v "$tool" > /dev/null 2>&1 || {
    echo "build-sources: $tool is required" >&2
    exit 1
  }
done

root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
source_dir="$work/orbweave-$version"
orig="orbweave_$version.orig.tar.xz"

git -C "$root" archive --format=tar --prefix="orbweave-$version/" --output="$work/source.tar" HEAD
tar -x -C "$work" -f "$work/source.tar"
rm "$work/source.tar"
rm -rf "$source_dir/site/assets" "$source_dir/site/pages" "$source_dir/site/worker" "$source_dir/docs" "$source_dir/packages" "$source_dir/bench"
(cd "$source_dir" && cargo vendor --locked --versioned-dirs vendor > /dev/null)
find "$source_dir/vendor" -type f -name '*.dll' -delete
node -e '
const { readFileSync, readdirSync, writeFileSync } = require("node:fs");
const { join } = require("node:path");
for (const crate of readdirSync(process.argv[1])) {
  const path = join(process.argv[1], crate, ".cargo-checksum.json");
  const sums = JSON.parse(readFileSync(path, "utf8"));
  sums.files = {};
  writeFileSync(path, JSON.stringify(sums));
}' "$source_dir/vendor"
tar -C "$work" --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf "$work/orig.tar" "orbweave-$version"
xz -9 -T1 -c "$work/orig.tar" > "$work/$orig"
rm "$work/orig.tar"

if [ "$#" -eq 0 ]; then
  node "$root/packaging/ppa/debian.mjs" series > "$work/series"
else
  printf '%s\n' "$@" > "$work/series"
fi

mkdir -p "$out"
cp "$work/$orig" "$out/"
while IFS= read -r series; do
  rm -rf "$source_dir/debian"
  node "$root/packaging/ppa/debian.mjs" render "$version" "$series" "$source_dir"
  (cd "$source_dir" && dpkg-buildpackage --build=source -d -nc -sa -us -uc < /dev/null)
  find "$work" -maxdepth 1 -type f \( -name '*.dsc' -o -name '*.debian.tar.xz' -o -name '*_source.changes' -o -name '*_source.buildinfo' \) -exec mv {} "$out/" \;
done < "$work/series"
ls -l "$out"
