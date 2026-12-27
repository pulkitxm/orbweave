# Releasing orbweave

One tag builds every artifact once, publishes one GitHub Release, and fans out to every install channel. Everything lives in `.github/workflows/release.yml`; the channel files are templates under `packaging/` rendered by `packaging/scripts/render.mjs`.

## Cutting a release

1. Run `node packaging/scripts/set-version.mjs <version>`. It sets `version` under `[workspace.package]` and on every `orbweave-*` path dependency in `Cargo.toml`, the workspace packages in `Cargo.lock`, `packages/npm/package.json` and `packages/pypi/pyproject.toml` (PEP 440 form: `0.2.0b1` for `0.2.0-beta.1`, `0.2.0.dev20261224` for `0.2.0-nightly.20261224`). `packaging/test/render.test.mjs` fails when they disagree.
2. Merge to `main`, then push the tag `v<version>` on that commit. The `meta` job refuses a tag that does not match `Cargo.toml`.
3. Tags without a prerelease part go to `stable`; `-beta.N` to `beta`; `-nightly.N` to `nightly` (GitHub prerelease, not marked latest).

Nightlies need no tag. `release.yml` runs every day at 02:40 UTC on `main`. When `main` moved since the newest `v*-nightly.*` tag, it builds `<workspace version>-nightly.<YYYYMMDD>` (the version is set in each build job with `set-version.mjs`, nothing is committed), creates the tag on that commit with the GitHub Release, and publishes to the nightly channel: the update manifest, npm `nightly`, a PyPI `.dev` release, the snap `edge` channel and the `nightly` Docker tags. Run the workflow by hand with `nightly` checked to publish one at once; a second run on the same day does nothing.

The same workflow runs on pull requests that touch packaging and on `workflow_dispatch`. Those runs build, bundle, install and test every artifact but publish nothing.

The release waits for the tests and the macOS, Windows and Linux builds, and each of these builds has to open a page first. The Docker, snap and PPA builds are separate: when one of them fails, only that channel goes without the version.

### When a job fails

Rerun the failed jobs of the same workflow run. A release that is already published keeps its files: the `release` job downloads them again and hands them to the channels, so checksums stay the same. A release that was left as a draft gets its files again and is then published. Do not rerun every job once the update manifest is out: `update-manifest` refuses a version it has already published. Never push a tag a second time after its release is out: the new run has a higher build number than the published files, and the `release` job stops because browsers would install that version again and again.

### What the last job looks at

`cargo xtask channels` asks every channel for the new version. For Docker it also compares `latest`, `full` and `vnc` (or the tags of the channel) with the images of this version, and for npm it reads the dist tag. It warns when the update manifest is not signed with every key in `crates/update/src/keys.rs`, which happens when `UPDATE_SIGNING_KEY_NEXT` is not set. A missing second signature stops nothing, but it has to be there before the first key can be replaced.

## Build numbers

`ORBWEAVE_BUILD` is `github.run_number` of `release.yml`, `ORBWEAVE_CHANNEL` comes from the tag and `ORBWEAVE_BUILD_TIME` is the job start in Unix seconds. The update client reads all three with `option_env!`; the build number also becomes `CFBundleVersion` and the manifest `build`.

## Release assets

Every asset is `orbweave-<version>-<target><suffix>`, the naming `site/worker/tools/make-manifest.mjs` classifies for the update manifest.

| Asset | Contents | Used by |
|---|---|---|
| `orbweave-<v>-macos-universal.app.zip` | `Orbweave.app` (arm64 and x86_64, `ditto` zip) | updater (`app_zip`), Homebrew cask, install.sh |
| `orbweave-<v>-macos-universal.dmg` | `Orbweave.app` and an `Applications` link | manual download |
| `orbweave-<v>-macos-universal.tar.gz` | `bin/orbweave`, `LICENSE`, `README.md` | cargo binstall, mise, ubi |
| `orbweave-<v>-macos-universal` | the universal binary | npm, PyPI |
| `orbweave-<v>-windows-{x64,arm64}.msi` | per-user MSI into `%LOCALAPPDATA%\Programs\Orbweave` | updater (`msi`), winget |
| `orbweave-<v>-windows-{x64,arm64}.zip` | `orbweave.exe`, `LICENSE.txt`, `README.md` | Scoop, Chocolatey, binstall, mise |
| `orbweave-<v>-windows-{x64,arm64}.exe` | the bare exe | updater (`exe`), install.ps1, npm, PyPI |
| `orbweave-<v>-linux-{x64,arm64}.tar.gz` | `bin/orbweave`, and under `share/` the desktop file, AppStream metainfo, hicolor icons, man page and shell completions | install.sh, Homebrew on Linux, AUR, snap, binstall, mise |
| `orbweave-<v>-linux-{x64,arm64}` | the bare ELF | updater (`bin`), Docker, npm, PyPI |
| `orbweave-<v>-channels.tar.gz` | rendered cask, Scoop, winget, Chocolatey, AUR and snap files | manual submission |
| `orbweave.rb`, `orbweave.json` | the cask and the Scoop manifest | tap and bucket |
| `SHA256SUMS` | SHA-256 of every file above | every installer |

`packaging/scripts/share-linux.sh` writes the `share/` folder of the tarball. The man page is `packaging/linux/orbweave.1`; the bash, zsh and fish completions come from the built binary (`orbweave completions <shell>`).

Each asset also gets a GitHub build provenance attestation (`gh attestation verify <file> --repo pulkitxm/orbweave`).

## macOS signing

There is no Apple Developer ID yet, so `packaging/scripts/bundle-macos.sh` signs the binary and the bundle ad hoc (`codesign --sign -`). Downloads through a browser or Homebrew carry the quarantine flag, and Gatekeeper refuses the first launch. Users open System Settings, Privacy & Security, and click Open Anyway, or run `xattr -dr com.apple.quarantine /Applications/Orbweave.app`. `install.sh` downloads with curl, which sets no quarantine flag, so it needs neither step.

When a Developer ID exists, set `MACOS_SIGN_IDENTITY` for the bundle step (the script then signs with the hardened runtime and a timestamp and signs the dmg), add notarization with `xcrun notarytool submit --wait` and `xcrun stapler staple` after it, set the `UPDATE_SIGNER_MACOS` variable to the Team ID, and remove the Gatekeeper caveat from the cask and the install page.

## Repository settings

| Name | Kind | Used by | Without it |
|---|---|---|---|
| `UPDATE_SIGNING_KEY`, `UPDATE_SIGNING_KEY_NEXT` | secrets in environment `update-signing` | `update-manifest` job | the manifest job fails; allow tags `v*` as well as `main` in the environment's deployment rules |
| `TAP_GITHUB_TOKEN` | secret, fine-grained token with contents write on `pulkitxm/homebrew-tap` and `pulkitxm/scoop-bucket` | `homebrew`, `scoop` | skipped; the tap and bucket pick up `orbweave.rb` and `orbweave.json` from the latest release on their own schedule |
| `WINGET_GITHUB_TOKEN` | secret, classic token with `public_repo` | `winget` | manifests are validated and attached to the release for manual submission |
| `CHOCOLATEY_API_KEY` | secret | `chocolatey` | the package is packed and installed from the release but not pushed |
| `AUR_SSH_PRIVATE_KEY` | secret, key registered on the AUR account that owns `orbweave-bin` | `aur` | the PKGBUILD is checked with `makepkg --verifysource` but not pushed |
| `SNAPCRAFT_STORE_CREDENTIALS` | secret from `snapcraft export-login` | `snap-publish` | the snaps are built, installed and run, and stay on the workflow run as `snap-x64` and `snap-arm64` |
| `NPM_TOKEN` | secret, automation token for the `@pulkitxm` scope | `npm` | skipped |
| `PYPI_API_TOKEN` | secret, token for the `orbweave` project | `pypi` | skipped |
| `CARGO_REGISTRY_TOKEN` | secret | `crates` | skipped |
| `LAUNCHPAD_SIGNING_KEY` | secret, ASCII-armored OpenPGP private key without a passphrase, registered on the Launchpad account that owns `ppa:pulkitxm/orbweave` | `ppa-upload` | the source packages are built, the noble package is built offline, installed and removed, and the sources stay on the workflow run as `ppa-sources` |

Docker images push to `ghcr.io/pulkitxm/orbweave` with `GITHUB_TOKEN`. `packaging/docker/Dockerfile` has three targets: `latest` (Liberation, DejaVu and emoji fonts), `full` (adds Noto with CJK and the libav and bad GStreamer plugins for H.264 playback and recording) and `vnc` (adds a view-only VNC server and web viewer on port 6080, started by `packaging/docker/vnc.sh`). Tags are `<version>`, `<channel>` and, for stable, `latest`, with `-full` and `-vnc` suffixes for the other targets (`full` and `vnc` for stable). The `docker` job fails when `latest` is over 250 MiB compressed.

## Channels

| Channel | How it updates |
|---|---|
| GitHub Releases | `release` job |
| Update manifest | `update-manifest.yml` called with `mode: publish`, which signs `manifest/<channel>.json` on the `update-manifests` branch; the site reads it from there |
| Homebrew (`brew install pulkitxm/tap/orbweave`) | one cask for macOS (app plus the `orbweave` command) and Linux (the tarball's binary), committed to `pulkitxm/homebrew-tap` |
| Scoop | `bucket/orbweave.json` in `pulkitxm/scoop-bucket`, with `checkver` and `autoupdate` |
| winget (`Pulkitxm.Orbweave`) | MSI manifests submitted with `wingetcreate submit`; see below |
| Chocolatey | portable zip with a shim and a Start menu shortcut, pushed to the community repository |
| AUR (`orbweave-bin`) | `PKGBUILD` and `.SRCINFO` pushed to `aur.archlinux.org/orbweave-bin.git` |
| Snap | strict confinement on `core24` with the `gnome` extension and its own copy of WebKitGTK 6.0, which the `gnome` runtime lacks, built per architecture from the Linux tarballs by the `snap` job and uploaded by `snap-publish` (`stable`, `beta`, or `edge` for nightlies) |
| npm (`@pulkitxm/orbweave`) | dependency-free wrapper that downloads the release binary on first run; `latest`, `beta` and `nightly` dist tags |
| PyPI (`orbweave`) | dependency-free wrapper for `uvx orbweave` and `pipx install orbweave` |
| crates.io | `cargo publish --workspace` publishes every library crate in dependency order, then `orbweave`; `[package.metadata.binstall]` points `cargo binstall` at the release archives |
| Ubuntu PPA (`ppa:pulkitxm/orbweave`) | stable only: `packaging/ppa/build-sources.sh` vendors the crates into one orig tarball and writes a source package per series (noble, resolute, stonking, tenacious, each with `cargo-1.97`); Launchpad builds amd64 and arm64 offline. The deb installs `/usr/bin/orbweave`, the desktop file, metainfo and icons, registers the `x-www-browser` and `gnome-www-browser` alternatives, installs an AppArmor profile that lets the page sandbox run on Ubuntu 24.04 and is built with `ORBWEAVE_INSTALL_SOURCE=apt` |
| Docker | `packaging/docker/Dockerfile`, built natively per architecture from the Linux binaries and merged into one manifest |
| Nix | `flake.nix` builds from source: `nix profile install github:pulkitxm/orbweave` |
| mise, ubi | read GitHub Releases directly, see below |

### First winget submission

New packages need a reviewed pull request to `microsoft/winget-pkgs`. After the first stable release, either set `WINGET_GITHUB_TOKEN` and rerun the `winget` job, or download `orbweave-<v>-channels.tar.gz`, then:

```sh
tar -xzf orbweave-<v>-channels.tar.gz winget
winget validate --manifest winget
wingetcreate submit --token <token> winget
```

Later versions go through the same job. The MSI `ProductCode` is derived from the version and architecture (`render.mjs product-code`), so the manifest can name it without opening the MSI.

### First PPA upload

Create the PPA `orbweave` on the Launchpad account `pulkitxm`, add the signing key's fingerprint to that account, and enable amd64 and arm64 in the PPA's settings. Set `LAUNCHPAD_SIGNING_KEY` and rerun `ppa-upload`. To upload by hand, download the `ppa-sources` artifact, then run `debsign` and `dput ppa:pulkitxm/orbweave <file>_source.changes` for each series.

### First AUR and Chocolatey uploads

Create the `orbweave-bin` package on the AUR by pushing the rendered `aur/PKGBUILD` and `aur/.SRCINFO` from the channels tarball to `ssh://aur@aur.archlinux.org/orbweave-bin.git`. Chocolatey moderates the first version by hand; `choco push` from the `chocolatey` job (or `choco pack chocolatey/orbweave.nuspec` and `choco push` locally) submits it.

### mise and ubi

```sh
mise use -g "github:pulkitxm/orbweave[asset_pattern=orbweave-*-macos-universal.tar.gz]"
mise use -g "github:pulkitxm/orbweave[asset_pattern=orbweave-*-linux-x64.tar.gz]"
ubi --project pulkitxm/orbweave --matching macos-universal.tar.gz --in ~/.local/bin
ubi --project pulkitxm/orbweave --matching linux-x64.tar.gz --in ~/.local/bin
```

On Linux arm64 use `linux-arm64.tar.gz`; on Windows use `windows-x64.zip` or `windows-arm64.zip`.

## Tests

| What | Where |
|---|---|
| Channel templates, checksums, product codes, `.SRCINFO`, icons | `packaging/test/render.test.mjs` |
| `install.sh` under `sh`, `dash` and `bash` against a fake release on a local HTTP server: latest and pinned versions, beta receipts, checksum mismatch, missing release | `packaging/test/install-sh.test.mjs` |
| `install.ps1` under Windows PowerShell 5.1 and PowerShell 7 against the same fake release | `packaging/test/install-ps1.test.mjs` |
| `npm pack` plus a global install, and `uv build` plus `uvx` and `uv tool install`, each running the downloaded binary | `packaging/test/wrappers-e2e.test.mjs` |
| npm and PyPI wrappers | `packages/npm/test/`, `packages/pypi/tests/` |
| Installing the real built assets with install.sh or install.ps1 | `packaging/test/release-assets.test.mjs`, run by each build job |
| The MSI installs per user, adds PATH and the Start menu entry, and uninstalls cleanly; the arm64 MSI on a Windows arm64 runner | `windows` and `windows-arm64-smoke` jobs |
| The built program opens a page and runs its script, before anything is published | `linux`, `macos`, `windows` (x64) and `windows-arm64-smoke` jobs (`packaging/test/opens-a-page.sh`) |
| The app bundle's Info.plist, signature and dmg; the Intel half answers `--version`, or a warning says that the runner cannot run it | `macos` job |
| The tags `latest`, `full` and `vnc`, the npm dist tag and the second signature | `channels` job (`crates/xtask/src/channels.rs`) |
| The Docker image runs as an unprivileged user with Xvfb | `docker` job |
| Docker calls the running container healthy, and it opens, reads and captures a page | `container` job of `ci.yml` (`packaging/test/container-e2e.sh`) |
| `makepkg --printsrcinfo` matches the rendered `.SRCINFO` and the sources verify | `aur` job |
| `nix flake check` and `nix build` | `nix.yml` |
| The snap builds from the Linux tarball on x64 and arm64, installs with strict confinement, opens a page, runs its script and lists its desktop file | `snap` job |
| A nightly version keeps `Cargo.lock` valid, and `set-version.mjs` edits only version fields | `packaging/test/set-version.test.mjs` and the `test` job |
| The PPA sources build for every series, and the noble package builds offline from them, installs, opens a page, removes and purges cleanly | `ppa` job (`packaging/ppa/test-package.sh`) |
| A clean Ubuntu, Debian, Fedora or Arch container installs, upgrades and removes the browser with `install.sh`, by hand | `packaging/test/clean-install.sh` |
| Release uploads can be repeated and no channel holds up another | `packaging/test/release-workflow.test.mjs` |
| The Homebrew cask installs the built app (macOS) and tarball (Linux x64) from a local tap, links `orbweave`, and only the macOS cask is marked `auto_updates` | `packaging/test/brew-cask.test.mjs`, run by the `macos` and `linux` jobs |
| The `latest`, `full` and `vnc` images: user, fonts, command, health check, the VNC password requirement and web viewer, and the size ceiling | `docker` job |

Run the local ones with:

```sh
node --test "packaging/test/*.test.mjs" "packages/npm/test/*.test.mjs"
python3 -m unittest discover -s packages/pypi/tests
shellcheck -s sh site/static/install.sh packaging/scripts/*.sh
actionlint
```

`packaging/scripts/icons.sh` regenerates `packaging/icons/`, `packaging/macos/AppIcon.icns` and `packaging/windows/orbweave.ico` from `site/static/favicon.svg` on macOS.
