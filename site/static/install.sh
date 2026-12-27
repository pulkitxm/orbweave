#!/bin/sh
set -eu

releases=${ORBWEAVE_RELEASES_URL:-https://github.com/pulkitxm/orbweave/releases}
version=${ORBWEAVE_VERSION:-}
bin_dir=${ORBWEAVE_BIN_DIR:-}
app_dir=${ORBWEAVE_APP_DIR:-}
uninstall=0
tmp=

say() {
  printf '%s\n' "$*"
}

fail() {
  printf 'orbweave install: %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<EOF
Install orbweave from its GitHub releases.

Usage: install.sh [--version <version>] [--bin-dir <dir>] [--app-dir <dir>] [--uninstall]

  --version   install this version, for example 0.2.0 (default: latest)
  --bin-dir   where the orbweave command goes (default: ~/.local/bin, or /usr/local/bin as root)
  --app-dir   macOS only: where Orbweave.app goes (default: /Applications if writable, else ~/Applications)
  --uninstall remove what this script installed; your browser data stays;
              run 'orbweave skills uninstall' first if you set up coding agents

The same settings can come from ORBWEAVE_VERSION, ORBWEAVE_BIN_DIR and ORBWEAVE_APP_DIR.
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version) [ "$#" -ge 2 ] || fail "--version needs a value"; version=$2; shift 2 ;;
    --version=*) version=${1#*=}; shift ;;
    --bin-dir) [ "$#" -ge 2 ] || fail "--bin-dir needs a value"; bin_dir=$2; shift 2 ;;
    --bin-dir=*) bin_dir=${1#*=}; shift ;;
    --app-dir) [ "$#" -ge 2 ] || fail "--app-dir needs a value"; app_dir=$2; shift 2 ;;
    --app-dir=*) app_dir=${1#*=}; shift ;;
    --uninstall) uninstall=1; shift ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; fail "unknown option $1" ;;
  esac
done

cleanup() {
  if [ -n "$tmp" ]; then
    rm -rf "$tmp"
  fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

need() {
  command -v "$1" > /dev/null 2>&1 || fail "$1 is required but was not found"
}

case "$releases" in
  https://*) proto='=https' ;;
  http://*) proto='=http,https' ;;
  *) fail "ORBWEAVE_RELEASES_URL must be an http or https URL" ;;
esac

if command -v curl > /dev/null 2>&1; then
  downloader=curl
elif command -v wget > /dev/null 2>&1; then
  downloader=wget
else
  fail "curl or wget is required"
fi

fetch() {
  if [ "$downloader" = curl ]; then
    curl --proto "$proto" --proto-redir "$proto" --fail --silent --show-error --location --retry 3 --output "$2" "$1"
  elif [ "$proto" = '=https' ]; then
    wget --https-only --quiet --tries=3 --output-document="$2" "$1"
  else
    wget --quiet --tries=3 --output-document="$2" "$1"
  fi
}

latest_tag() {
  if [ "$downloader" = curl ]; then
    final=$(curl --proto "$proto" --proto-redir "$proto" --fail --silent --show-error --location --retry 3 --output /dev/null --write-out '%{url_effective}' "$releases/latest") || return 1
  else
    final=$(wget --max-redirect=10 --server-response --spider "$releases/latest" 2>&1 | sed -n 's/^ *[Ll]ocation: *//p' | tail -n 1 | tr -d '\r')
  fi
  case "$final" in
    */tag/v*) printf '%s\n' "${final##*/tag/}" ;;
    *) return 1 ;;
  esac
}

sha256_of() {
  if command -v sha256sum > /dev/null 2>&1; then
    sha256sum "$1" | cut -d ' ' -f 1
  elif command -v shasum > /dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d ' ' -f 1
  elif command -v openssl > /dev/null 2>&1; then
    openssl dgst -sha256 -r "$1" | cut -d ' ' -f 1
  else
    fail "sha256sum, shasum or openssl is required to verify the download"
  fi
}

on_path() {
  case ":$PATH:" in
    *":$1:"*) return 0 ;;
    *) return 1 ;;
  esac
}

os=$(uname -s)
arch=$(uname -m)
case "$os" in
  Darwin) target="macos-universal" ;;
  Linux)
    case "$arch" in
      x86_64 | amd64) target="linux-x64" ;;
      aarch64 | arm64) target="linux-arm64" ;;
      *) fail "Linux on $arch is not supported; orbweave ships x64 and arm64 builds" ;;
    esac
    ;;
  MINGW* | MSYS* | CYGWIN* | Windows_NT)
    fail "on Windows, run: powershell -c \"irm https://orbweave.pulkit.page/install.ps1 | iex\""
    ;;
  *) fail "$os is not supported; orbweave runs on macOS, Windows and Linux" ;;
esac

if [ "$os" = Darwin ]; then
  macos=$(sw_vers -productVersion 2> /dev/null || echo 0)
  if [ "${macos%%.*}" -lt 26 ] 2> /dev/null; then
    fail "orbweave needs macOS 26 or newer, this Mac runs $macos"
  fi
fi

if [ "$(id -u)" -eq 0 ]; then
  root=1
else
  root=0
fi
if [ -z "$bin_dir" ]; then
  if [ "$root" -eq 1 ]; then
    bin_dir=/usr/local/bin
  else
    bin_dir="$HOME/.local/bin"
  fi
fi
if [ "$root" -eq 1 ]; then
  home=/opt/orbweave
  share=/usr/local/share
else
  share="${XDG_DATA_HOME:-$HOME/.local/share}"
  home="$share/orbweave"
fi

make_dir() {
  [ ! -d "$1" ] || return 0
  make_dir "$(dirname "$1")"
  mkdir "$1"
  printf '%s\n' "$1" >> "$home/bin/created-dirs"
}

refresh_desktop_caches() {
  if command -v update-desktop-database > /dev/null 2>&1; then
    update-desktop-database -q "$share/applications" 2> /dev/null || true
  fi
  if [ -e "$share/icons/hicolor/icon-theme.cache" ] && command -v gtk-update-icon-cache > /dev/null 2>&1; then
    gtk-update-icon-cache -q -t "$share/icons/hicolor" 2> /dev/null || true
  fi
}

remove_link() {
  if [ -L "$bin_dir/orbweave" ] && [ "$(readlink "$bin_dir/orbweave")" = "$1" ]; then
    rm -f "$bin_dir/orbweave"
    removed=1
  fi
}

remove_backup_jobs() {
  units="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
  jobs=0
  for service in "$units"/orbweave-backup-*.service; do
    if [ -f "$service" ] && grep -qF "ExecStart=\"$exe\"" "$service"; then
      timer="${service%.service}.timer"
      systemctl --user disable --now "${timer##*/}" > /dev/null 2>&1 || true
      rm -f "$service" "$timer" "$units/timers.target.wants/${timer##*/}"
      jobs=1
    fi
  done
  if [ "$jobs" -eq 1 ]; then
    systemctl --user daemon-reload > /dev/null 2>&1 || true
  fi
  if crontab -l 2> /dev/null | grep -qF "$exe"; then
    crontab -l > "$tmp/crontab"
    ORBWEAVE_EXE=$exe awk '
      held != "" { if (index($0, ENVIRON["ORBWEAVE_EXE"])) { held = ""; next } print held; held = "" }
      /^# orbweave-backup:/ { held = $0; next }
      { print }
      END { if (held != "") print held }' "$tmp/crontab" > "$tmp/crontab.new"
    if [ -s "$tmp/crontab.new" ]; then
      crontab "$tmp/crontab.new" && jobs=1
    else
      crontab -r && jobs=1
    fi
  fi
  if [ "$jobs" -eq 1 ]; then
    say "Turned off the scheduled backups. The backups themselves stay."
  fi
}

remove_default_browser() {
  id=page.pulkit.orbweave.desktop
  for dir in "$share" /usr/local/share /usr/share; do
    [ ! -e "$dir/applications/$id" ] || return 0
  done
  for list in "${XDG_CONFIG_HOME:-$HOME/.config}"/*mimeapps.list; do
    if [ -f "$list" ] && grep -qF "$id" "$list"; then
      sed -e "/$id/{" -e "s/$id;\{0,1\}//g" -e '/=;*$/d' -e '}' "$list" > "$tmp/mimeapps.list"
      if grep -q = "$tmp/mimeapps.list"; then
        cat "$tmp/mimeapps.list" > "$list"
      else
        rm -f "$list"
      fi
    fi
  done
}

apparmor_profile=/etc/apparmor.d/orbweave-install-script

needs_apparmor_profile() {
  [ "$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns 2> /dev/null)" = 1 ] &&
    [ ! -e /etc/apparmor.d/bwrap-userns-restrict ] && [ ! -e /.dockerenv ] && [ ! -e /run/.containerenv ]
}

print_apparmor_profile() {
  printf 'abi <abi/4.0>,\ninclude <tunables/global>\n\nprofile orbweave-install-script "%s" flags=(unconfined) {\n  userns,\n}\n' "$home/bin/orbweave"
}

allow_sandbox() {
  needs_apparmor_profile || return 0
  if [ "$root" -eq 1 ]; then
    print_apparmor_profile > "$apparmor_profile"
    if apparmor_parser -r "$apparmor_profile"; then
      say "Allowed the page sandbox in $apparmor_profile"
      return 0
    fi
    rm -f "$apparmor_profile"
  elif [ -f "$apparmor_profile" ] && [ "$(cat "$apparmor_profile")" = "$(print_apparmor_profile)" ]; then
    return 0
  else
    print_apparmor_profile > "$home/bin/apparmor-profile"
  fi
  say ""
  say "This system blocks the sandbox that keeps web pages apart, so pages will not open yet."
  if [ "$root" -eq 0 ]; then
    say "Allow it for orbweave with:"
    say "  sudo cp '$home/bin/apparmor-profile' $apparmor_profile && sudo apparmor_parser -r $apparmor_profile"
  fi
}

remove_apparmor_profile() {
  [ -f "$apparmor_profile" ] && [ "$(cat "$apparmor_profile")" = "$(print_apparmor_profile)" ] || return 0
  if [ "$root" -eq 1 ]; then
    apparmor_parser -R "$apparmor_profile" 2> /dev/null || true
    rm -f "$apparmor_profile"
  else
    say "Remove the sandbox permission with:"
    say "  sudo apparmor_parser -R $apparmor_profile; sudo rm $apparmor_profile"
  fi
}

uninstall_macos() {
  for dir in ${app_dir:+"$app_dir"} /Applications "$HOME/Applications"; do
    exe="$dir/Orbweave.app/Contents/MacOS/orbweave"
    if [ -L "$bin_dir/orbweave" ] && [ "$(readlink "$bin_dir/orbweave")" = "$exe" ]; then
      remove_link "$exe"
      rm -rf "$dir/Orbweave.app"
      for left in new previous transaction.json history.json lock starting quit; do
        rm -rf "$dir/.Orbweave.app.$left"
      done
    fi
  done
}

uninstall_linux() {
  exe="$home/bin/orbweave"
  remove_link "$exe"
  if [ -f "$home/bin/install.json" ]; then
    removed=1
    for file in orbweave install.json apparmor-profile \
      .orbweave.new .orbweave.previous .orbweave.copying \
      .orbweave.transaction.json .orbweave.history.json .orbweave.lock \
      .orbweave.starting .orbweave.quit; do
      rm -f "$home/bin/$file"
    done
    for file in \
      applications/page.pulkit.orbweave.desktop \
      metainfo/page.pulkit.orbweave.metainfo.xml \
      icons/hicolor/scalable/apps/page.pulkit.orbweave.svg \
      man/man1/orbweave.1.gz \
      bash-completion/completions/orbweave \
      zsh/site-functions/_orbweave \
      fish/vendor_completions.d/orbweave.fish; do
      rm -f "$share/$file"
    done
    for size in 16 32 48 64 128 256 512; do
      rm -f "$share/icons/hicolor/${size}x${size}/apps/page.pulkit.orbweave.png"
    done
    remove_backup_jobs
    remove_default_browser
    remove_apparmor_profile
    refresh_desktop_caches
    if [ -f "$share/applications/mimeinfo.cache" ] && [ -z "$(find "$share/applications" -name '*.desktop' | head -n 1)" ]; then
      rm -f "$share/applications/mimeinfo.cache"
    fi
    if [ -f "$home/bin/created-dirs" ]; then
      sort -r "$home/bin/created-dirs" > "$home/bin/.created-dirs.sorted"
      rm -f "$home/bin/created-dirs"
      while IFS= read -r dir; do
        [ "$dir" = "$home/bin" ] || [ "$dir" = "$home" ] || rmdir "$dir" 2> /dev/null || true
      done < "$home/bin/.created-dirs.sorted"
      rm -f "$home/bin/.created-dirs.sorted"
    fi
    rmdir "$home/bin" "$home" 2> /dev/null || true
  fi
}

if [ "$uninstall" -eq 1 ]; then
  tmp=$(mktemp -d 2> /dev/null || mktemp -d -t orbweave)
  removed=0
  if [ "$os" = Darwin ]; then
    uninstall_macos
  else
    uninstall_linux
  fi
  [ "$removed" -eq 1 ] || fail "found no orbweave installed by this script with a link in $bin_dir"
  say "Removed orbweave. Your browser data was not touched."
  exit 0
fi

if [ "$os" = Linux ] && ldd --version 2>&1 | grep -qi musl; then
  fail "the Linux builds need glibc, and this system uses musl; run the Docker image instead: docker run --rm ghcr.io/pulkitxm/orbweave --version"
fi

if [ -z "$version" ]; then
  tag=$(latest_tag) || fail "could not find the latest release at $releases; orbweave may not be released yet"
else
  tag=v${version#v}
fi
version=${tag#v}
case "$version" in
  *[!0-9A-Za-z.-]* | "") fail "version $version is not valid" ;;
esac
case "$version" in
  *-beta*) channel=beta ;;
  *-nightly*) channel=nightly ;;
  *) channel=stable ;;
esac

if [ "$target" = macos-universal ]; then
  asset="orbweave-$version-$target.app.zip"
else
  asset="orbweave-$version-$target.tar.gz"
fi

tmp=$(mktemp -d 2> /dev/null || mktemp -d -t orbweave)
say "Downloading orbweave $version for $target"
fetch "$releases/download/$tag/SHA256SUMS" "$tmp/SHA256SUMS" || fail "could not download SHA256SUMS for $tag; check that the version exists"
fetch "$releases/download/$tag/$asset" "$tmp/$asset" || fail "could not download $asset"
expected=$(awk -v name="$asset" '$2 == name || $2 == "*" name { print $1; exit }' "$tmp/SHA256SUMS")
[ -n "$expected" ] || fail "SHA256SUMS has no entry for $asset"
actual=$(sha256_of "$tmp/$asset")
if [ "$actual" != "$expected" ]; then
  fail "checksum mismatch for $asset: expected $expected, got $actual"
fi
say "Verified SHA-256 $actual"

replace_dir() {
  if [ -e "$2" ]; then
    rm -rf "$2.previous"
    mv "$2" "$2.previous"
    mv "$1" "$2"
    rm -rf "$2.previous"
  else
    mv "$1" "$2"
  fi
}

install_macos() {
  need ditto
  mkdir -p "$bin_dir"
  if [ -z "$app_dir" ]; then
    if [ -w /Applications ]; then
      app_dir=/Applications
    else
      app_dir="$HOME/Applications"
    fi
  fi
  mkdir -p "$app_dir"
  ditto -x -k "$tmp/$asset" "$tmp/app"
  [ -x "$tmp/app/Orbweave.app/Contents/MacOS/orbweave" ] || fail "$asset does not contain Orbweave.app"
  rm -rf "$app_dir/.Orbweave.app.new"
  ditto "$tmp/app/Orbweave.app" "$app_dir/.Orbweave.app.new"
  replace_dir "$app_dir/.Orbweave.app.new" "$app_dir/Orbweave.app"
  exe="$app_dir/Orbweave.app/Contents/MacOS/orbweave"
  ln -sf "$exe" "$bin_dir/orbweave"
  say "Installed Orbweave.app to $app_dir"
}

install_linux() {
  tar -xzf "$tmp/$asset" -C "$tmp"
  unpacked="$tmp/orbweave-$version-$target"
  [ -x "$unpacked/bin/orbweave" ] || fail "$asset does not contain bin/orbweave"
  glibc=$(ldd "$unpacked/bin/orbweave" 2>&1 | sed -n "s/.*version .GLIBC_\([0-9.]*\). not found.*/\1/p" | sort -V | tail -n 1)
  [ -z "$glibc" ] || fail "orbweave $version needs glibc $glibc or newer, which comes with Ubuntu 24.04, Debian 13 and Fedora 40; this system is older"
  mkdir -p "$home/bin"
  make_dir "$bin_dir"
  cp "$unpacked/bin/orbweave" "$home/bin/.orbweave.new"
  chmod 755 "$home/bin/.orbweave.new"
  mv -f "$home/bin/.orbweave.new" "$home/bin/orbweave"
  exe="$home/bin/orbweave"
  printf '{"schema":1,"source":"direct","layout":"bin","channel":"%s"}\n' "$channel" > "$home/bin/install.json"
  ln -sf "$exe" "$bin_dir/orbweave"

  make_dir "$share/applications"
  make_dir "$share/metainfo"
  case "$exe" in
    *[!A-Za-z0-9_./+-]*) exec_field="\"$(printf '%s' "$exe" | sed -e 's/\\/\\\\\\\\/g' -e 's/["`$]/\\\\&/g')\"" ;;
    *) exec_field=$exe ;;
  esac
  replacement=$(printf '%s' "$exec_field" | sed 's/[\\|&]/\\&/g')
  sed "s|^Exec=orbweave|Exec=$replacement|" "$unpacked/share/applications/page.pulkit.orbweave.desktop" > "$share/applications/page.pulkit.orbweave.desktop"
  cp "$unpacked/share/metainfo/page.pulkit.orbweave.metainfo.xml" "$share/metainfo/"
  (cd "$unpacked/share" && find . -type f ! -path './applications/*' ! -path './metainfo/*') | while IFS= read -r file; do
    make_dir "$share/$(dirname "${file#./}")"
    cp "$unpacked/share/$file" "$share/${file#./}"
  done
  refresh_desktop_caches
  say "Installed orbweave to $exe"
}

has_library() {
  if { ldconfig -p || /sbin/ldconfig -p; } 2> /dev/null | grep -qF "$1 "; then
    return 0
  fi
  for dir in /lib /lib64 /usr/lib /usr/lib64 /usr/local/lib /usr/local/lib64 /lib/*-linux-gnu /usr/lib/*-linux-gnu; do
    [ ! -e "$dir/$1" ] || return 0
  done
  return 1
}

check_linux_libraries() {
  missing=
  for library in libglib-2.0.so.0 libgtk-4.so.1 libwebkitgtk-6.0.so.4; do
    has_library "$library" || missing="$missing $library"
  done
  [ -n "$missing" ] || return 0
  say ""
  say "orbweave needs GTK 4 and WebKitGTK 6.0, and these libraries are missing:$missing"
  if command -v apt-get > /dev/null 2>&1; then
    say "Install them with: sudo apt install libgtk-4-1 libwebkitgtk-6.0-4 glib-networking"
  elif command -v dnf > /dev/null 2>&1; then
    say "Install them with: sudo dnf install gtk4 webkitgtk6.0 glib-networking"
  elif command -v pacman > /dev/null 2>&1; then
    say "Install them with: sudo pacman -S --needed gtk4 webkitgtk-6.0 glib-networking"
  elif command -v zypper > /dev/null 2>&1; then
    say "Install them with: sudo zypper install libgtk-4-1 libwebkitgtk-6_0-4 glib-networking"
  else
    say "Install GTK 4, WebKitGTK 6.0 and glib-networking with your package manager."
  fi
}

if [ "$os" = Darwin ]; then
  install_macos
else
  install_linux
  check_linux_libraries
  allow_sandbox
fi

say "Linked $bin_dir/orbweave"
say ""
if on_path "$bin_dir"; then
  say "Next steps:"
  say "  orbweave --version"
else
  say "Add $bin_dir to your PATH, for example in ~/.profile:"
  say "  export PATH=\"$bin_dir:\$PATH\""
  say ""
  say "Next steps:"
  say "  $bin_dir/orbweave --version"
fi
say "  orbweave                  open the browser"
say "  orbweave skills install   connect your coding agents"
say "Docs: https://orbweave.pulkit.page/docs/quickstart/"
