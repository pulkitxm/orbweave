import { chmodSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

export const MAINTAINER = "Pulkit <65671483+pulkitxm@users.noreply.github.com>";

export const SERIES = Object.freeze({
  noble: { release: "24.04", rust: "1.97" },
  resolute: { release: "26.04", rust: "1.97" },
  stonking: { release: "26.10", rust: "1.97" },
  tenacious: { release: "27.04", rust: "1.97" },
});

const STABLE = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

const DESCRIPTION = `Orbweave is a small browser on the web engine of your system, WebKitGTK
on Linux. It keeps work in Spaces with their own cookies, pinned tabs and
theme, and every action is available to coding agents through a command
line, an MCP server and skills.`;

function paragraph(text) {
  return text
    .trim()
    .split("\n")
    .map((line) => (line.trim() === "" ? " ." : ` ${line}`))
    .join("\n");
}

export function packageVersion(version, series) {
  return `${version}-1~ubuntu${SERIES[series].release}`;
}

export function control(series) {
  const { rust } = SERIES[series];
  return `Source: orbweave
Section: web
Priority: optional
Maintainer: ${MAINTAINER}
Build-Depends: debhelper-compat (= 13), dh-apparmor, cargo-${rust}, rustc-${rust}, pkgconf, libglib2.0-dev, libgtk-4-dev, libwebkitgtk-6.0-dev
Standards-Version: 4.7.0
Homepage: https://orbweave.pulkit.page
Vcs-Browser: https://github.com/pulkitxm/orbweave
Vcs-Git: https://github.com/pulkitxm/orbweave.git
Rules-Requires-Root: no

Package: orbweave
Architecture: amd64 arm64
Depends: \${shlibs:Depends}, \${misc:Depends}, libgtk-4-1, libwebkitgtk-6.0-4, glib-networking, libsoup-3.0-0, libsecret-1-0, libgcrypt20, zlib1g, libglib2.0-0t64 | libglib2.0-0
Recommends: gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-libav, libpoppler-glib8t64 | libpoppler-glib8, xvfb
Provides: www-browser
Description: agent-first browser with Spaces
${paragraph(DESCRIPTION)}
`;
}

export function rules(series) {
  const { rust } = SERIES[series];
  return `#!/usr/bin/make -f

include /usr/share/dpkg/pkg-info.mk

export PATH := /usr/lib/rust-${rust}/bin:$(PATH)
export HOME := $(CURDIR)/debian/home
export CARGO_HOME := $(CURDIR)/debian/cargo-home
export ORBWEAVE_INSTALL_SOURCE := apt
export ORBWEAVE_CHANNEL := stable
export CARGO_PROFILE_RELEASE_LTO := thin
export CARGO_BUILD_JOBS := 2

VENDORED := --config 'source.crates-io.replace-with="vendored-sources"' \\
\t--config 'source.vendored-sources.directory="vendor"'
BINARY := target/release/orbweave
PACKAGE := debian/orbweave

%:
\tdh $@

override_dh_auto_configure:

override_dh_auto_build:
\tcargo build --release --locked --offline --package orbweave $(VENDORED)

override_dh_auto_test:
\t$(BINARY) --version

override_dh_auto_install:
\tinstall -D -m 0755 $(BINARY) $(PACKAGE)/usr/bin/orbweave
\tsh packaging/scripts/share-linux.sh $(DEB_VERSION_UPSTREAM) "$$(date -u -d @$(SOURCE_DATE_EPOCH) +%Y-%m-%d)" $(BINARY) $(PACKAGE)/usr/share
\tmv $(PACKAGE)/usr/share/zsh/site-functions $(PACKAGE)/usr/share/zsh/vendor-completions
\tinstall -D -m 0644 packaging/linux/orbweave.apparmor $(PACKAGE)/etc/apparmor.d/orbweave
\tdh_apparmor --package=orbweave --profile-name=orbweave

override_dh_auto_clean:
\trm -rf target debian/home debian/cargo-home

override_dh_dwz:
`;
}

export function changelog(version, series, date) {
  return `orbweave (${packageVersion(version, series)}) ${series}; urgency=medium

  * Release ${version}.

 -- ${MAINTAINER}  ${date.toUTCString().replace("GMT", "+0000")}
`;
}

export function copyright(license) {
  return `Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: orbweave
Source: https://github.com/pulkitxm/orbweave

Files: *
Copyright: 2026 Pulkit
License: MIT

Files: packaging/linux/page.pulkit.orbweave.metainfo.xml
Copyright: 2026 Pulkit
License: CC0-1.0

Files: vendor/*
Copyright: The authors of each vendored crate
License: various
 Each vendored crate carries its own license in its directory and Cargo.toml.

License: CC0-1.0
 On Debian systems, the full text of the Creative Commons Zero 1.0 license
 is in /usr/share/common-licenses/CC0-1.0.

License: MIT
${paragraph(license)}
`;
}

export function overrides() {
  return "orbweave: uses-dpkg-database-directly [usr/bin/orbweave]\n";
}

export function sourceOverrides() {
  return `source-is-missing [crates/ui/assets/settings-fields.js]
source-is-missing [crates/orbweave/src/commands/browse/js/translate.js]
`;
}

export function postinst() {
  return `#!/bin/sh
set -e
if [ "$1" = configure ]; then
  update-alternatives --install /usr/bin/x-www-browser x-www-browser /usr/bin/orbweave 40
  update-alternatives --install /usr/bin/gnome-www-browser gnome-www-browser /usr/bin/orbweave 40
fi
#DEBHELPER#
`;
}

export function prerm() {
  return `#!/bin/sh
set -e
if [ "$1" = remove ] || [ "$1" = deconfigure ]; then
  update-alternatives --remove x-www-browser /usr/bin/orbweave
  update-alternatives --remove gnome-www-browser /usr/bin/orbweave
fi
#DEBHELPER#
`;
}

export function render(version, series, date = new Date()) {
  if (!STABLE.test(version)) {
    throw new Error(`the PPA takes stable versions like 1.2.3, not ${version}`);
  }
  if (!(series in SERIES)) {
    throw new Error(`unknown series ${series}; known: ${Object.keys(SERIES).join(", ")}`);
  }
  return {
    control: control(series),
    rules: rules(series),
    changelog: changelog(version, series, date),
    copyright: copyright(readFileSync(join(ROOT, "LICENSE"), "utf8")),
    "orbweave.lintian-overrides": overrides(),
    "orbweave.postinst": postinst(),
    "orbweave.prerm": prerm(),
    "source/format": "3.0 (quilt)\n",
    "source/lintian-overrides": sourceOverrides(),
  };
}

export function write(files, debian) {
  for (const [name, text] of Object.entries(files)) {
    const path = join(debian, name);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
  }
  for (const name of ["rules", "orbweave.postinst", "orbweave.prerm"]) {
    chmodSync(join(debian, name), 0o755);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [command, ...rest] = process.argv.slice(2);
  try {
    if (command === "series") {
      process.stdout.write(Object.keys(SERIES).join("\n") + "\n");
    } else if (command === "render") {
      const [version, series, out] = rest;
      if (!version || !series || !out) {
        throw new Error("usage: debian.mjs render <version> <series> <source dir>");
      }
      write(render(version, series), join(out, "debian"));
    } else {
      throw new Error("usage: debian.mjs <series|render> ...");
    }
  } catch (e) {
    process.stderr.write(`debian: ${e.message}\n`);
    process.exit(1);
  }
}
