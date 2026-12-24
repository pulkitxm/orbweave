#!/bin/sh
set -eu
if [ "$#" -ne 4 ]; then
  echo "usage: bundle-macos.sh <version> <build> <universal binary> <out dir>" >&2
  exit 2
fi
version=$1
build=$2
binary=$3
out=$4
root=$(cd "$(dirname "$0")/../.." && pwd)
identity=${MACOS_SIGN_IDENTITY:--}
export COPYFILE_DISABLE=1
name="orbweave-$version-macos-universal"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

sign() {
  if [ "$identity" = "-" ]; then
    codesign --force --sign - "$1"
  else
    codesign --force --sign "$identity" --options runtime --timestamp "$1"
  fi
}

archs=$(lipo -archs "$binary")
case "$archs" in
  *arm64*x86_64* | *x86_64*arm64*) ;;
  *) echo "$binary is not universal: $archs" >&2; exit 1 ;;
esac

app="$work/Orbweave.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
sed -e "s/@VERSION@/$version/g" -e "s/@BUILD@/$build/g" "$root/packaging/macos/Info.plist" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" > /dev/null
printf 'APPL????' > "$app/Contents/PkgInfo"
cp "$root/packaging/macos/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
cp "$binary" "$app/Contents/MacOS/orbweave"
chmod 755 "$app/Contents/MacOS/orbweave"
sign "$app/Contents/MacOS/orbweave"
sign "$app"
codesign --verify --strict --verbose=2 "$app"

rm -rf "$out/Orbweave.app"
ditto "$app" "$out/Orbweave.app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$out/$name.app.zip"

mkdir -p "$work/dmg"
ditto "$app" "$work/dmg/Orbweave.app"
ln -s /Applications "$work/dmg/Applications"
rm -f "$out/$name.dmg"
hdiutil create -quiet -volname Orbweave -srcfolder "$work/dmg" -fs HFS+ -format UDZO -ov "$out/$name.dmg"
if [ "$identity" != "-" ]; then
  codesign --force --sign "$identity" --timestamp "$out/$name.dmg"
fi

cp "$binary" "$out/$name"
chmod 755 "$out/$name"
sign "$out/$name"

mkdir -p "$work/$name/bin"
cp "$out/$name" "$work/$name/bin/orbweave"
cp "$root/LICENSE" "$root/README.md" "$work/$name/"
tar -C "$work" -czf "$out/$name.tar.gz" "$name"
