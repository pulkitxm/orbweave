#!/bin/sh
set -eu

if [ "$#" -ne 1 ]; then
  echo "usage: test-package.sh <dsc file>" >&2
  exit 2
fi

work=$(mktemp -d)
dpkg-source -x "$1" "$work/source"
sudo apt-get update
sudo apt-get install --yes --no-install-recommends devscripts equivs
(cd "$work/source" && sudo mk-build-deps --install --remove --tool 'apt-get --yes --no-install-recommends' debian/control)
(cd "$work/source" && dpkg-buildpackage --build=binary -us -uc)

deb=$(find "$work" -maxdepth 1 -name 'orbweave_*.deb' | head -n 1)
test -n "$deb"
dpkg-deb --info "$deb"
dpkg-deb --contents "$deb"
sudo apt-get install --yes "$deb"
orbweave --version
test -s /usr/share/applications/page.pulkit.orbweave.desktop
test -s /usr/share/metainfo/page.pulkit.orbweave.metainfo.xml
test -s /usr/share/icons/hicolor/512x512/apps/page.pulkit.orbweave.png
dpkg -L orbweave > "$work/files"
for file in \
  bin/orbweave \
  share/man/man1/orbweave.1.gz \
  share/bash-completion/completions/orbweave \
  share/zsh/vendor-completions/_orbweave \
  share/fish/vendor_completions.d/orbweave.fish; do
  grep -qx "/usr/$file" "$work/files"
done
update-alternatives --query x-www-browser | grep -q /usr/bin/orbweave
sh "$(dirname "$0")/../test/opens-a-page.sh" orbweave
sudo apt-get remove --yes orbweave
if update-alternatives --query x-www-browser 2> /dev/null | grep -q /usr/bin/orbweave; then
  echo "removing the package left the x-www-browser alternative behind" >&2
  exit 1
fi
sudo apt-get purge --yes orbweave
if [ -e /etc/apparmor.d/orbweave ]; then
  echo "purging the package left its AppArmor profile behind" >&2
  exit 1
fi
