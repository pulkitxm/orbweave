# Install channels: OS stores, distro repos, language managers, containers

Status: research, December 2026. Nothing was compiled for this report. `orbweave` is the CLI and package name, `Orbweave` the display name (see `naming.md`). Timelines are typical, community-reported figures, not SLAs. Items marked "verify" were not confirmed from a primary source during this pass.

## TL;DR

- One GitHub Release per tag is the single source of truth. Every channel either downloads from it, repackages its assets, or builds from its source tarball. Nothing is built twice for the same target except where a channel insists on building from source (Flathub, PPA, nixpkgs, distro archives, conda-forge).
- The product shape forces three cross-cutting decisions before any channel work: (1) macOS ships both a notarized `.app` and a bare CLI binary with an embedded Info.plist; (2) Linux binaries link WebKitGTK 4.1 and GTK 3 at load time through wry, so every Linux channel must declare or document those runtime libraries, and distro floor is Ubuntu 22.04 / Debian 12 / current Fedora; (3) the built-in updater must stand down when a package manager owns the install.
- Signing is the gate for the biggest channels: Apple Developer ID + notarization ($99/yr) is mandatory for an official Homebrew cask (unsigned casks were scheduled to be disabled in September 2026) and for a sane first launch. On Windows, an individual developer outside the US/Canada cannot use Azure Artifact Signing public trust, so use SignPath Foundation (free for OSS) or a Certum open source certificate; the Microsoft Store signs MSIX packages itself.
- Two corrections to the owner's standing list: `snap --classic` will very likely be refused for a browser (classic is reserved for categories like IDEs, compilers, terminals), so plan strict confinement with the `gnome` extension; and `brew install pulkitxm/tap/orbweave` should become a cask for the `.app` with a `binary` stanza for the CLI, with the formula kept for Linux and CLI-only users.
- Recommended stack: a native GitHub Actions build matrix (no cross-compiling GUI targets), `cargo-packager` for desktop bundles (.app, .dmg, NSIS, MSI), `nfpm` for deb/rpm/apk/archlinux, then a fan-out of independent publish jobs that each use the established tool for that channel. GoReleaser Pro with the `prebuilt` builder is the paid alternative that collapses most of the publish layer into one YAML file. `dist` (cargo-dist) is a good fit for CLI tools but does not build `.app` bundles or Linux packages, so it covers only part of this product.
- Tier 1 at launch is 25+ channels, all self-serve and automated. Tier 2 adds the reviewed stores (Flathub, Snap, Microsoft Store, Chocolatey if not already approved, official Homebrew cask) and multi-distro build services. Tier 3 is distro archives and niche package managers that need a sponsor, notability, or a from-source port.

## 1. Cross-cutting requirements (do these once, every channel benefits)

### 1.1 Release asset naming

Auto-detecting installers (mise `github:` backend, ubi, eget, cargo-binstall, aqua scaffolding, webi, install.sh) all work with zero per-channel config if assets follow Rust target triples and carry no version in the filename, which also gives stable `releases/latest/download/...` URLs:

| Asset | Contents |
|---|---|
| `orbweave-aarch64-apple-darwin.tar.gz` | bare CLI binary (embedded Info.plist), LICENSE, README |
| `orbweave-x86_64-apple-darwin.tar.gz` | same, x64 |
| `orbweave-universal-apple-darwin.tar.gz` | lipo universal binary |
| `Orbweave-universal.dmg`, `Orbweave-universal.app.zip` | notarized, stapled `.app` (binary at `Contents/MacOS/orbweave`) |
| `orbweave-x86_64-pc-windows-msvc.zip`, `orbweave-aarch64-pc-windows-msvc.zip` | signed `orbweave.exe` |
| `orbweave-x86_64-pc-windows-msvc.msi`, `...-aarch64-....msi` | signed per-user MSI |
| `orbweave-x86_64-pc-windows-msvc-setup.exe` (+arm64) | signed NSIS installer |
| `orbweave-x86_64.msix` (+arm64, `.msixbundle`) | Store upload and signed sideload builds |
| `orbweave-x86_64-unknown-linux-gnu.tar.gz`, `orbweave-aarch64-unknown-linux-gnu.tar.gz` | binary, `.desktop`, metainfo, icons, AppArmor profile |
| `orbweave_<ver>_amd64.deb`, `_arm64.deb`, `.x86_64.rpm`, `.aarch64.rpm`, `.apk`, `.pkg.tar.zst` | nfpm outputs (versioned names are conventional for these) |
| `orbweave-x86_64-unknown-freebsd.tar.gz` | optional |
| `SHA256SUMS`, `SHA256SUMS.sig` (minisign or cosign bundle), `*.intoto.jsonl` | checksums and provenance |
| `source.tar.gz` with `vendor/` | vendored crates for offline builders (PPA, Flathub, OBS, distro ports) |

Attach GitHub artifact attestations (`actions/attest-build-provenance`) to every asset so users can run `gh attestation verify`. aqua and mise can verify these and cosign/SLSA bundles automatically.

### 1.2 macOS: `.app` and bare binary from one build

- GUI channels (cask, DMG, install.sh default, Mac App Store) ship the `.app`. CLI channels (formula, npm, PyPI, cargo, mise, ubi, nix) ship the bare binary.
- Embed an Info.plist into the bare binary with the linker flag `-sectcreate __TEXT __info_plist Info.plist`. That gives the unbundled executable a bundle identifier so WKWebView data stores, notifications and keychain ACLs behave close to the `.app` case.
- When the bare binary is asked to open the GUI and the `.app` exists (in `/Applications` or `~/Applications`), it should hand off to the `.app` (`open -b <bundle id> --args ...`) so there is one GUI identity per machine.
- Keychain vault caveat: keychain item ACLs are bound to the code signature. A from-source build (homebrew-core, nixpkgs, MacPorts, `cargo install`) is ad-hoc signed and will not see items written by the Developer ID build, and vice versa. Document this, or store the vault key under an access group that the Developer ID builds share and accept that source builds get a separate vault.
- Hardened runtime entitlements for the Developer ID build: `com.apple.security.cs.allow-jit` is not needed for WKWebView (JIT runs in Apple's WebContent process), so keep entitlements minimal. Notarize with `notarytool` using an App Store Connect API key, staple the `.app` and the `.dmg`.
- x64 builds: cross-compile `x86_64-apple-darwin` on an arm64 runner (works natively with Xcode, no zig needed), then `lipo` a universal binary. Use an Intel runner only if a test needs one.

### 1.3 Linux: WebKitGTK 4.1 runtime contract

wry on Linux links `libwebkit2gtk-4.1.so.0`, `libjavascriptcoregtk-4.1.so.0`, `libsoup-3.0.so.0` and `libgtk-3.so.0` at load time. Consequences:

- The binary will not start at all (dynamic loader error) on a host without those libraries, even for pure CLI subcommands like `orbweave --version`. This matters for npm, PyPI, cargo-binstall, mise, ubi, Homebrew on Linux and minimal CI images. Mitigation options, in order of preference:
  1. Accept it, document `apt install libwebkit2gtk-4.1-0` / `dnf install webkit2gtk4.1` / `pacman -S webkit2gtk-4.1`, and have install.sh, the devcontainer Feature, the GitHub Action and the Docker image install them.
  2. Later, if headless or CLI-only use on bare servers becomes important: a tiny launcher that checks for the libraries and prints the install command, or an optional `-cli` build without the GUI feature. Both cost the "single binary" purity, so defer.
- Distro floor: WebKitGTK 4.1 is in Ubuntu 22.04+, Debian 12+, current Fedora, Arch, openSUSE Tumbleweed, Alpine, NixOS, FreeBSD ports. Not in Ubuntu 20.04 or Debian 11. Build Linux release binaries on `ubuntu-22.04` and `ubuntu-22.04-arm` runners so the glibc floor (2.35) matches the WebKitGTK floor.
- Package dependency names: Debian/Ubuntu `libwebkit2gtk-4.1-0, libgtk-3-0t64 | libgtk-3-0` (the t64 rename landed in Ubuntu 24.04 and Debian 13, so use an alternative), Fedora/RHEL family `webkit2gtk4.1, gtk3`, openSUSE `libwebkit2gtk-4_1-0`, Arch `webkit2gtk-4.1 gtk3`, Alpine `webkit2gtk-4.1`.
- WebKit process sandbox: if the browser enables WebKitGTK's bubblewrap sandbox (it should, for a browser), Ubuntu 23.10+ restricts unprivileged user namespaces for unconfined binaries. Ship an AppArmor profile at `/etc/apparmor.d/orbweave` with a `userns,` rule in the deb (the same fix Chrome and VS Code use). Flatpak and Snap handle this differently (Flatpak via its own portal-based sub-sandbox, Snap via the `browser-support` interface).
- Desktop integration files in every Linux package: `/usr/share/applications/page.pulkit.Orbweave.desktop`, `/usr/share/metainfo/page.pulkit.Orbweave.metainfo.xml` (AppStream, needed for GNOME Software / KDE Discover listings and Flathub), hicolor icons, optional `x-scheme-handler/http(s)` MIME entries so it can be set as default browser.

### 1.4 Windows: WebView2 runtime

- WebView2 Evergreen ships with Windows 11 and was pushed to supported Windows 10. MSI and NSIS installers should still embed the 2 MB Evergreen bootstrapper and run it only when the runtime is missing. The portable zip should detect a missing runtime and print the download link.
- Build `aarch64-pc-windows-msvc` natively on `windows-11-arm` runners (free for public repos).
- Install per user (`%LOCALAPPDATA%\Programs\Orbweave`) by default so no admin prompt; add the CLI directory to the user PATH.

### 1.5 Update ownership

Self-update (`orbweave update`) is only correct for install.sh, install.ps1 and direct downloads. Detect manager-owned installs by executable path (`/opt/homebrew/`, `/home/linuxbrew/`, `/nix/store/`, `/snap/`, `/app/` inside Flatpak, `WindowsApps`, `scoop\apps`, `chocolatey\lib`, `node_modules`, `site-packages`, `.cargo/bin`, mise and aqua install dirs, `/usr/bin` owned by dpkg/rpm) and print the right upgrade command instead. Casks should set `auto_updates true` only if the in-app updater stays enabled for cask installs.

### 1.6 MSRV and distro builders

The workspace is edition 2024 with `rust-version = "1.88"`. Any channel that builds with the distro's own rustc (Debian, Ubuntu PPA, Fedora official, Alpine, Guix, FreeBSD ports, conda-forge) is limited by that rustc. Debian 13 and older Ubuntu LTS releases ship older compilers than 1.88, so those channels either need a newer series, a versioned `rustc-1.xx` package if the series provides one (verify per series), or a raised-MSRV-aware plan. Keeping MSRV conservative directly widens tier 3.

### 1.7 Near-zero dependencies is a packaging asset

Debian, Fedora official, Guix and (to a lesser degree) Gentoo and FreeBSD want every crate packaged separately or listed explicitly. A small dependency tree is the single biggest effort reducer for those channels. The unavoidable heavy subtree is wry plus tao plus gtk-rs/webkit2gtk-rs; gtk-rs is already in most distros, wry and tao mostly are not, so distro maintainers will need to package those two first.

## 2. Signing and trust (what each channel needs)

| Need | Recommended route | Cost | Notes |
|---|---|---|---|
| macOS Developer ID + notarization | Apple Developer Program, individual | $99/yr | Mandatory for official cask, removes Gatekeeper dialogs for DMG/zip. Same membership also enables a Mac App Store edition. |
| Windows Authenticode (exe, msi, NSIS) | SignPath Foundation (free for OSS, GitHub Actions integration) or Certum Open Source Code Signing (low cost, cloud key) or SSL.com eSigner | free to roughly $100 to $300/yr | Azure Artifact Signing public trust is limited to individuals in the US and Canada, so it is likely unavailable to the owner as an individual. EV no longer grants instant SmartScreen reputation, so OV is enough. |
| Microsoft Store MSIX | Store re-signs packages | free (individual Partner Center registration is listed as free; some locales still show a one-time fee, verify) | Unsigned upload is fine. Unpackaged MSI/EXE Store listings must be signed by you. |
| MSIX sideload / App Installer | Same Authenticode cert as above | | Self-signed certs are not trusted by default. |
| APT / RPM / APK repos | Dedicated GPG signing subkey in CI secrets; abuild key for apk | free | Publish the public key at `https://orbweave.pulkit.page/key.gpg`. |
| Containers | cosign keyless (GitHub OIDC) + SBOM and provenance attestations from buildx | free | |
| Blobs | GitHub artifact attestations + minisign or cosign signature on `SHA256SUMS` | free | |
| npm, PyPI, crates.io, RubyGems | Trusted publishing (OIDC) from GitHub Actions | free | npm classic tokens were revoked in December 2025; npm now also has staged publishing defaults for new trusted publisher configs. crates.io and PyPI both support trusted publishing; PyPI also stores PEP 740 attestations. |
| Flathub, Snap Store, Launchpad PPA, OBS, COPR | Platform signs | free | |

## 3. Channel catalog

Effort: S = under a day, M = a few days, L = a week or more, XL = ongoing negotiation with a distro. "Fit" is whether the full GUI browser plus CLI plus MCP server works through that channel.

### 3.1 macOS

| Channel | Fit | Effort | Review / timeline | CI automation | Tier |
|---|---|---|---|---|---|
| Own tap cask `brew install --cask pulkitxm/tap/orbweave` | Full. Cask installs `.app`, `binary "#{appdir}/Orbweave.app/Contents/MacOS/orbweave"` links the CLI | S | None | Commit cask from CI (GoReleaser `homebrew_casks`, or a template rendered by a job, or `brew bump-cask-pr` against own tap) | 1 |
| Own tap formula `brew install pulkitxm/tap/orbweave` | CLI plus GUI from bare binary on macOS; on Linuxbrew it needs system WebKitGTK | S | None | Same job, formula pointing at the tarballs with sha256 | 1 |
| Official homebrew/cask | Full | S once eligible | PR review, usually days. Needs notarization and notability: 30 forks / 30 watchers / 75 stars normally, 90 / 90 / 225 when self-submitted by the owner | `BrewTestBot` autobumps casks with `livecheck`, so after acceptance no CI is needed | 2 (when the star count is reached) |
| homebrew-core formula | Weak. Core must build from source and does not want GUI `.app` builds; a browser whose main value is the GUI is a poor fit. Only worth it if `orbweave` is genuinely useful as a CLI (for example headless automation) | M | PR review, days to weeks; same notability thresholds | autobump once in core | 3 |
| DMG / `.app.zip` direct download | Full | S | None | `cargo-packager` or `create-dmg` + `notarytool` + `stapler` | 1 |
| install.sh (`curl -LsSf https://orbweave.pulkit.page/install.sh \| sh`) | Full. Installs `.app` to `~/Applications`, symlinks CLI into `~/.local/bin` | S | None | Static script, version-agnostic, served from GitHub Pages or Cloudflare | 1 |
| MacPorts | CLI plus GUI from source | M | PR to `macports/macports-ports`, days to weeks | `cargo2port` generates the crate list; `port livecheck` then bump PRs | 3 |
| Mac App Store | Reduced. Sandbox allows `network.client` and `network.server` (so a localhost streamable HTTP MCP server can work), user-selected files and Downloads. It does not allow a CLI on PATH, a stdio MCP server launched by an outside agent (sandbox-inherit helpers only work when spawned by the app), access to arbitrary paths for screenshots and uploads, or a self-updater. Review risk for an automation server is real | L | App Review, typically 1 to 3 days per version, can reject | `xcrun altool` / App Store Connect API upload from CI | 3 (optional "Lite" edition) |
| Setapp | Poor fit. Curated, subscription-revenue model, requires their framework; aimed at paid apps | L | Application and curation, weeks | | No |

### 3.2 Windows

| Channel | Fit | Effort | Review / timeline | CI automation | Tier |
|---|---|---|---|---|---|
| Portable zip | Full | S | None | Zip in build job | 1 |
| install.ps1 (`irm https://orbweave.pulkit.page/install.ps1 \| iex`) | Full | S | None | Static script | 1 |
| MSI (WiX) | Full. Per-user MSI, PATH entry, Start Menu shortcut, WebView2 bootstrapper | M | None | `cargo-packager` (WiX 3) or `cargo-wix` (WiX 3); WiX 4+ via `wix build` directly if WiX 3 tooling becomes a problem | 1 |
| NSIS / Inno Setup exe | Full, smaller and more flexible than MSI | S | None | `cargo-packager` NSIS target | 1 (pick MSI or NSIS as the "installer" asset; shipping both is cheap) |
| winget `Pulkitxm.Orbweave` | Full. Supports msi, nsis, msix and zip-with-portable installer types; portable zip gets a command alias | S | PR to `microsoft/winget-pkgs`, automated validation plus moderator, usually 1 to 3 days | `komac` (or the `winget-releaser` action built on it) opens the PR on release | 1 |
| winget msstore source | Full via Store | 0 after Store listing | | `winget install <StoreId>` works automatically | 2 |
| Scoop own bucket `pulkitxm/scoop-bucket` | Full; `shortcuts` field adds a Start Menu entry | S | None | `checkver` + `autoupdate` in the manifest, Excavator action or a CI commit | 1 |
| Scoop Extras | Full (Main is for CLI tools; a GUI browser belongs in Extras) | S | PR review, needs some notability, days to weeks | Excavator autoupdate in Extras after merge | 3 |
| Chocolatey community repo | Full. Package downloads the release zip or MSI with checksums (embedding is also allowed for OSS with VERIFICATION.txt) | M | Automated validator and verifier, then human moderation for the first version (days to weeks, occasional long backlogs); later versions of a trusted package move fast | `choco pack` + `choco push` on a Windows runner; Chocolatey-AU for updater scripts | 1 (submit at launch because the first moderation is slow) |
| Microsoft Store (MSIX) | Full. Win32 full-trust MSIX with `runFullTrust` (justify in submission options), `uap5:AppExecutionAlias` puts `orbweave` on PATH, full-trust apps are not subject to AppContainer loopback restrictions so localhost MCP works. AppData writes are virtualized, so keep WebView2 user data under the package's local app data | M | Certification, typically 1 to 3 business days per update. Store policy requires browsers to use the platform engine, which WebView2 satisfies | Partner Center submission API or `msstore` CLI (`microsoft/microsoft-store-apppublisher` action) | 2 |
| Microsoft Store (unpackaged MSI/EXE listing) | Full, but Store does not manage updates and you must sign the installer | S | Certification as above | Same API, points at the hosted signed MSI URL | Alternative to MSIX, pick one |
| MSIX sideload / App Installer | Full | S | None | Signed MSIX + `.appinstaller` file on the site for auto-update | 3 |
| UniGetUI (WingetUI) | Full | 0 | Consumes winget, Scoop and Chocolatey automatically | none | free coverage |
| PowerShell Gallery module, .NET global tool, Ninite | Poor fit or not open to submission | | | | No |

### 3.3 Linux: repositories and build services

| Channel | Fit | Effort | Review / timeline | CI automation | Tier |
|---|---|---|---|---|---|
| `.deb` / `.rpm` / `.apk` / `.pkg.tar.zst` direct download | Full (deps declared) | S | None | `nfpm` from the prebuilt binary; `cargo-deb` and `cargo-generate-rpm` are alternatives that can compute shlib deps automatically | 1 |
| Own APT repo (`apt.pulkit.page` or `orbweave.pulkit.page/apt`) | Full | M | None | `aptly` or `reprepro` in CI, GPG-signed `InRelease`, synced to Cloudflare R2 (free egress) behind a custom domain. GitHub Pages works but has a 1 GB site soft limit and 100 MB per file, so prune old versions. Users get a deb822 file: `/etc/apt/sources.list.d/orbweave.sources` with `Types: deb`, `URIs:`, `Suites: stable`, `Components: main`, `Signed-By: /etc/apt/keyrings/orbweave.gpg` | 1 |
| Own RPM repo | Full | S (same infra) | None | `createrepo_c` + `rpm --addsign` + signed `repomd.xml`, `.repo` file on the site | 1 |
| Hosted alternative: Cloudsmith OSS tier or packagecloud | Full | S | Account approval for OSS tier | push from CI; hosts deb, rpm, apk, and more in one place | Alternative to self-hosting |
| Debian `extrepo` listing | Full (points at own APT repo) | S | PR to `extrepo-data` on Salsa | none after merge | 2 |
| deb-get | Full (points at own APT repo or release debs) | S | PR, days | none | 2 |
| Pacstall (`-bin` pacscript) | Full | S | PR to `pacstall-programs`, days | bump PRs | 3 |
| Ubuntu PPA (`ppa:pulkitxm/orbweave`) | Full | L | No review, but Launchpad builds only from signed source packages, offline. Needs vendored crates and a rustc at least the MSRV on each series (jammy, noble, resolute 26.04). Repackaging the prebuilt binary inside a source package works technically but is fragile and frowned upon | `debuild -S` + `dput` from CI with a Launchpad-registered GPG key; Launchpad builds amd64 and arm64 | 2 (the own APT repo covers the same users with far less pain; keep the PPA because the owner's other tools already use it) |
| openSUSE Build Service (OBS) `home:pulkitxm` | Full. One spec/debian/PKGBUILD set builds signed repos for openSUSE, Fedora, Debian, Ubuntu, Arch, x86_64 and aarch64, mirrored on download.opensuse.org | M | None for home projects | OBS source services (`obs_scm`, cargo vendor service) triggered by a webhook or `osc` from CI | 2 (strong alternative to running PPA + COPR separately) |
| Fedora COPR (`dnf copr enable pulkitxm/orbweave`) | Full | M | None | Builds from SRPM; GitHub webhook or `copr-cli build` from CI; chroots for Fedora, EPEL/CentOS Stream and others | 2 |
| Snap (`snap install orbweave`) | Full with strict confinement: `extensions: [gnome]` supplies GTK and WebKitGTK through the GNOME content snap; plugs `network`, `network-bind` (control server), `browser-support`, `home`, `removable-media`, `desktop`, `wayland`, `x11`, `opengl`, `audio-playback`, `password-manager-service` or the secret service for the vault. Classic confinement requests must fit an approved category (IDEs, compilers, terminals and similar); browsers such as Firefox and Chromium ship strict, so expect a classic request to be declined | M | Automated review; `browser-support` with `allow-sandbox` and some auto-connections need a forum store-request and human approval (days). Name registration needs no review if unclaimed | Snapcraft with `plugin: dump` over the release tarball (no compile), `snapcore/action-build` + `action-publish` per arch on native runners, `SNAPCRAFT_STORE_CREDENTIALS` | 2 |
| Flathub (`flatpak install flathub page.pulkit.Orbweave`) | Mostly full, with sandbox costs (below) | L | Human review of the new-app PR to `flathub/flathub`, community reports range from days to a few weeks. Must build entirely from source, no binaries in the PR, offline build. App ID domain must be controlled by the submitter: `page.pulkit.Orbweave` is verified with a token at `https://pulkit.page/.well-known/org.flathub.VerifiedApps.txt` (or use `io.github.pulkitxm.Orbweave`). Plain "web wrapper" apps are rejected, a real browser is fine (GNOME Web is on Flathub) | After acceptance you own `flathub/page.pulkit.Orbweave`; `flatpak-external-data-checker` (x-checker-data) opens update PRs automatically on each GitHub Release; `flatpak-cargo-generator` turns `Cargo.lock` into `cargo-sources.json` (tiny with near-zero deps) | 2 |
| AppImage | Partial. Bundling WebKitGTK means also bundling its WebKitWebProcess/NetworkProcess helpers and dealing with Mesa/EGL and sandbox differences across distros; results are 80 to 120 MB and break more often than other formats. Ubuntu 22.04+ also lacks FUSE 2 by default unless the new static type-2 runtime is used | M to L | None | `cargo-packager` AppImage target or `linuxdeploy` + `linuxdeploy-plugin-gtk`; embed `gh-releases-zsync` update info | 3 |
| AppImageHub, AM (Application Manager), Gear Lever | Listing for the AppImage | S | PR to `AppImage/appimage.github.io` and the AM database | none | 3 |
| AUR `orbweave-bin` | Full | S | None (community comments) | `KSXGitHub/github-actions-deploy-aur` pushes the PKGBUILD over SSH on release; `namcap` in CI | 1 |
| AUR `orbweave-git` and `orbweave` (from source tarball) | Full | S | None | Same action; `-git` rarely needs updates | 2 |
| Homebrew on Linux (formula in own tap) | CLI fine; GUI needs system WebKitGTK and GTK outside brew | S | None | Same formula as macOS with Linux URLs | 1 (free with the tap) |

Flatpak implications for an agent-first browser:

- Network: `--share=network` shares the host network namespace, so a localhost TCP control server inside the sandbox is reachable from host agents. A Unix socket under `$XDG_RUNTIME_DIR/app/page.pulkit.Orbweave/` is also visible on the host at the same path.
- CLI and stdio MCP: Flatpak does not put `orbweave` on PATH. Agents must run `flatpak run --command=orbweave page.pulkit.Orbweave mcp`, or the exported launcher `/var/lib/flatpak/exports/bin/page.pulkit.Orbweave` (user installs: `~/.local/share/flatpak/exports/bin/`). Document a one-line shell alias and MCP config snippet.
- Files: agents that pass host paths (upload this file, save screenshot here) hit the sandbox. Request `--filesystem=xdg-download` and use the document/file chooser portals; reviewers push back on `--filesystem=home` but browsers often get it with justification. Paths outside granted locations must go through portals or be rejected with a clear error.
- Vault: use the Secret portal or `--talk-name=org.freedesktop.secrets`.
- Recording demos: ScreenCast portal (PipeWire), not direct X11 capture.
- Spawning host processes needs `flatpak-spawn --host` via `--talk-name=org.freedesktop.Flatpak`, which is a sandbox escape that Flathub rarely grants. Design the agent features so they never need it.
- Runtime: current `org.gnome.Platform` (50 or 51 at time of writing) provides WebKitGTK 4.1, GTK 3 and libsoup 3. WebKit's own sub-sandbox works inside Flatpak through the portal, as GNOME Web shows.

### 3.4 Linux: distro archives and source-based systems

| Channel | Fit | Effort | Review / timeline | Notes | Tier |
|---|---|---|---|---|---|
| Debian official (then Ubuntu by sync) | Full | XL | ITP bug, packaging on Salsa, a Debian Developer sponsor (mentors.debian.net), ftpmaster NEW queue (weeks to months). Every crate must be in Debian; wry and tao probably need packaging first via the Rust team's `debcargo-conf`. Compiler is the archive rustc, so MSRV matters | Near-zero deps is the deciding factor. Lands in testing/unstable first, stable only with the next release | 3 |
| Fedora official | Full | XL | Package review on Bugzilla, sponsor into the packager group, Rust SIG tooling `rust2rpm`; Fedora's Rust policy prefers system crates with limited vendoring allowances (verify current rules) | Weeks to months | 3 |
| Arch official (extra) | Full | XL | No application process; a Package Maintainer must choose to adopt it, usually after AUR popularity | Popular `-bin`/source AUR packages are the path | 3 |
| Alpine aports (testing, later community) | Full on musl | M | Merge request on gitlab.alpinelinux.org, days to weeks; builds from source against `webkit2gtk-4.1-dev` | Also useful for Alpine-based containers. Own apk repo via nfpm + `abuild-sign` is the faster tier 1 alternative | 3 |
| Gentoo GURU | Full | M | Join GURU (low bar), push ebuild, reviewed before reaching the main branch | `cargo.eclass`, `pycargoebuild` generates the CRATES list | 3 |
| Void (void-packages) | Full | M | PR review; maintainers are selective about new leaf packages, expect pushback until there are users | `xbps-src` template with `build_style=cargo` | 3 |
| NixOS nixpkgs | Full | M | PR to `pkgs/by-name/`, review days to months; `r-ryantm` bot auto-bumps afterwards | `rustPlatform.buildRustPackage` with `cargoLock.lockFile`, `wrapGAppsHook3` on Linux, Apple SDK on Darwin. Unlocks Devbox and `nix-env -iA nixpkgs.orbweave` | 3 (start the PR in tier 2, merge time is outside your control) |
| Own Nix flake (`nix profile install github:pulkitxm/orbweave`) | Full | S | None | From-source flake compiles on the user's machine; add a Cachix binary cache (free for OSS) and a `orbweave-bin` flake output that fetches release binaries (`autoPatchelfHook` on Linux) so installs do not compile | 1 |
| Guix | Full | L | Patch to Guix via their contribution process; each crate as a Guix package (newer importer from lockfiles helps); Guix rustc may lag MSRV | Own Guix channel is faster | 3 |
| Solus | Full | M | Package request to Solus maintainers | Small audience | 3 |
| openSUSE Factory / Tumbleweed | Full | M | Submit from an OBS devel project, review days to weeks | Natural next step after OBS home project | 3 |
| FreeBSD ports / pkg | Full if the code builds on FreeBSD (wry/tao GTK backend; verify) | M | Port submission via Bugzilla or Phabricator review (verify current GitHub PR acceptance), committer review days to months; binaries via the pkg build cluster | `USES=cargo gnome`, `USE_GNOME=gtk30`, depend on `www/webkit2-gtk` 4.1 flavor (verify flavor name). Build-test in CI with `vmactions/freebsd-vm` | 3 |
| OpenBSD / NetBSD pkgsrc | Possible | L | Port review | Only after FreeBSD works | No (for now) |
| Termux | Not applicable (no GTK desktop) | | | | No |

### 3.5 Language and developer package managers

| Channel | Fit | Effort | Review | Mechanism | Tier |
|---|---|---|---|---|---|
| npm `npm i -g @pulkitxm/orbweave` (also `bun add -g`, `pnpm add -g`, `yarn global add`, `npx`/`bunx`/`pnpm dlx`) | CLI and MCP full; GUI works on macOS and Windows from the bare binary, on Linux needs system WebKitGTK | M | None | esbuild/biome pattern: meta package `@pulkitxm/orbweave` with `optionalDependencies` on `@pulkitxm/orbweave-darwin-arm64`, `-darwin-x64`, `-linux-x64-gnu`, `-linux-arm64-gnu`, `-win32-x64`, `-win32-arm64`, each with `os`, `cpu` and `libc` fields; a small JS bin shim resolves and `execFileSync`s the platform binary. No postinstall download, so it works with `--ignore-scripts`, pnpm and Yarn PnP. Publish with trusted publishing and provenance. Add `mcpName` for the MCP Registry | 1 |
| Deno `deno install -g npm:@pulkitxm/orbweave` | Same as npm | 0 | | Works off the npm packages | 1 (document only) |
| JSR | Not for binaries | S | | Only if you ship a TypeScript client SDK for the control API | 3 (SDK) |
| PyPI `uvx orbweave`, `uv tool install`, `pipx install`, `pip install` | Same as npm | M | None | Wheels whose only payload is the binary in `scripts` (the ruff/uv pattern). Either `maturin build --bindings bin` in the build matrix or a small step that packs prebuilt binaries into wheels, so the binary is compiled once. Linux tags: auditwheel will try to vendor WebKitGTK and GTK (wrong for a GUI app), so skip repair and tag `manylinux_2_35_x86_64` / `aarch64` explicitly (`maturin --auditwheel skip --compatibility manylinux_2_35`), and document the system deps. Wheels for `macosx_11_0_arm64`, `macosx_10_12_x86_64` (or universal2), `win_amd64`, `win_arm64`. Trusted publishing with attestations. README needs the `mcp-name:` marker for the MCP Registry | 1 |
| conda-forge (and pixi `pixi global install orbweave`, mamba, micromamba) | CLI full; Linux GUI depends on WebKitGTK being available in conda-forge or the host (verify) | M | PR to `conda-forge/staged-recipes`, review days to weeks; feedstock bot auto-bumps afterwards | `rattler-build` recipe building from source with conda-forge's Rust | 3 |
| crates.io `cargo install --locked orbweave` | Full, but compiles on the user's machine (heavy, needs Xcode CLT on macOS and `libwebkit2gtk-4.1-dev` on Linux) | S | None | `cargo publish` via crates.io trusted publishing. Name must be free on crates.io (naming research treats it as a hard blocker) | 1 |
| cargo-binstall `cargo binstall orbweave` | Full, no compile | S | None | `[package.metadata.binstall]` with `pkg-url = "{ repo }/releases/download/v{ version }/orbweave-{ target }{ archive-suffix }"`; signature verification via `[package.metadata.binstall.signing]` (minisign) | 1 |
| mise `github:` backend (`mise use -g github:pulkitxm/orbweave`) | Full | 0 | None | Auto-detects assets by OS/arch; verifies GitHub attestations | 1 |
| mise registry short name (`mise use -g orbweave`) | Full | S | PR to mise `registry.toml`, quick | Maps the short name to `aqua:` and `github:` backends | 2 |
| aqua registry (`aqua g -i pulkitxm/orbweave`, also mise `aqua:` backend) | Full | S | PR to `aquaproj/aqua-registry`, scaffolded with `aqua gr`, usually merged within days | Supports checksum, cosign, SLSA and GitHub attestation verification; Renovate keeps versions current | 1 |
| ubi, eget | Full | 0 | None | Depend only on asset naming | 1 (document only) |
| asdf plugin `pulkitxm/asdf-orbweave` | Full | S | Optional listing PR in the asdf plugin index | From the asdf plugin template, downloads release assets | 2 |
| proto plugin | Full | S | None (TOML plugin in own repo) | TOML plugin describing download URLs per platform | 2 |
| pkgx pantry | Full | M | PR to `pkgxdev/pantry`, builds from source on their CI | `package.yml` with Rust build | 2 |
| webi (webinstall.dev) | Full | S | PR to `webinstall/webi-installers`; project activity is lower than it was (verify) | `releases.js` + `install.sh` + `install.ps1` | 3 |
| Devbox | Full | 0 | | `devbox add github:pulkitxm/orbweave` (flake ref) now, `devbox add orbweave` after nixpkgs | 1 (document only) |
| RubyGems binary gem | Possible: per-platform gems (`arm64-darwin`, `x86_64-darwin`, `x86_64-linux`, `aarch64-linux`, `x64-mingw-ucrt`) carrying the binary, like `tailwindcss-ruby` | M | None | `gem build` per platform, trusted publishing. Low demand from this audience | 3 |
| Go `go install` | Not applicable | | | | No |

### 3.6 Containers, CI and cloud sandboxes

| Channel | Fit | Effort | Review | Mechanism | Tier |
|---|---|---|---|---|---|
| Docker Hub `pulkitxm/orbweave` + GHCR `ghcr.io/pulkitxm/orbweave` (linux/amd64, linux/arm64) | Agent and MCP use, headless by default, optional noVNC view | M | None (apply to Docker-Sponsored Open Source for the badge and rate limits) | `debian:trixie-slim` or `ubuntu:24.04` base, `apt install libwebkit2gtk-4.1-0 xvfb fonts-noto dbus-x11`, `COPY --from` the release binary per `TARGETARCH` (no compile in Docker), non-root user, entrypoint wraps `xvfb-run`; set software rendering envs (`LIBGL_ALWAYS_SOFTWARE=1`, and disable the DMA-BUF renderer) for WebKitGTK under Xvfb. `docker/build-push-action` with provenance and SBOM, cosign keyless sign, tags `latest`, `1`, `1.2`, `1.2.3`. Expect a 400 to 600 MB image | 1 |
| devcontainer Feature `ghcr.io/pulkitxm/devcontainer-features/orbweave` | Full in Codespaces, Gitpod/Ona, VS Code Dev Containers, DevPod | S | Optional PR to the containers.dev collection index | `devcontainer-feature.json` + `install.sh` (downloads the release binary, installs WebKitGTK and Xvfb, `version` and `headless` options), published with `devcontainers/action` | 1 |
| GitHub Action `uses: pulkitxm/setup-orbweave@v1` | Full on all three runner OSes | S | Marketplace listing is instant | Composite or JS action using the tool cache, installs Linux libs, optional Xvfb, outputs the binary path; lets users drive the browser in CI and e2e tests | 1 |
| Codespaces / Gitpod (Ona) prebuilt config | Full | 0 | | Covered by the Feature; add a `.devcontainer` in the repo | 1 (document) |
| E2B template | Full headless | S | Public template listing | Template built from the Docker image or an `e2b.Dockerfile`, `e2b template build` | 2 |
| Daytona snapshot | Full headless | S | | Snapshot from `pulkitxm/orbweave` image | 2 |
| Modal image | Full headless | S | | Docs snippet: `modal.Image.from_registry("pulkitxm/orbweave")` | 2 |
| Vercel Sandbox snapshot | CLI and remote use; GUI depends on WebKitGTK availability on the Amazon Linux 2023 base image (verify; likely missing) | S | | Install step in a snapshot, or connect to a browser running elsewhere | 3 |
| Cloudflare Sandbox/Containers, Fly Machines, Railway and Render templates | Full headless | S each | Template galleries have light review | All take the Docker image | 3 |

### 3.7 Agent ecosystem registries (install surfaces for an MCP server)

These are outside classic package management but are where agent users discover and install MCP servers. They mostly point at the npm, PyPI or OCI packages above.

| Channel | Effort | Mechanism | Tier |
|---|---|---|---|
| Official MCP Registry (`registry.modelcontextprotocol.io`) | S | `server.json` referencing the npm package (`mcpName` in package.json), PyPI package (`mcp-name:` README marker), OCI image (label) and optionally an MCPB bundle; namespace `io.github.pulkitxm/orbweave` via GitHub OIDC or `page.pulkit/orbweave` via DNS; `mcp-publisher publish` from CI. Registry is still marked preview | 1 |
| MCP Bundle (`.mcpb`) for one-click install in Claude Desktop and compatible clients | S | Binary-type server bundle per platform, attached to the release (verify binary server support in the current MCPB spec) | 2 |
| Docker MCP Catalog | S | PR to `docker/mcp-registry` pointing at the image | 2 |
| Aggregators (Smithery, Glama, PulseMCP, mcp.so), VS Code and Cursor MCP galleries | S | Most crawl the official registry; claim listings | 2 |
| Agent plugin/skill marketplaces (for example a Claude Code plugin bundling skills and the MCP config) | S | Plugin manifest repo; points at the installed binary | 2 |

## 4. Tool choice for automation

| Tool | Strengths for this project | Gaps |
|---|---|---|
| Native GitHub Actions matrix | Required anyway: WebKitGTK, AppKit and WebView2 linking plus macOS signing want native runners. Free arm64 Linux and Windows runners for public repos | You write the YAML |
| `cargo-packager` (CrabNebula) | One config for `.app`, `.dmg`, NSIS, MSI (WiX 3), `.deb`, AppImage, pacman; Tauri lineage, knows WebKitGTK and WebView2 bootstrapper handling | No RPM in its documented formats (verify), no publishing |
| `nfpm` | deb, rpm, apk, archlinux from one YAML and a prebuilt binary, no distro tooling needed, signs packages | You list dependencies by hand (see 1.3) |
| `cargo-deb`, `cargo-generate-rpm` | Read metadata from Cargo.toml; `cargo-deb` computes shlib deps with `$auto` | Per-format, Rust-only |
| `cargo-wix` | Mature MSI generation | WiX 3 only (verify), MSI only |
| `dist` (cargo-dist) | Plans and runs native build matrices, shell and PowerShell installers, Homebrew formula, npm wrapper, MSI, attestations, macOS codesign | CLI-centric: no `.app`/cask, no deb/rpm, no winget/scoop/choco/AUR/snap/flatpak/docker. Release cadence slowed in 2025 (0.30.x in December 2025, verify current activity). Its npm installer downloads at install time rather than using platform optionalDependencies |
| GoReleaser OSS (v2.5+ Rust builder) | Huge publisher set: Homebrew formula and casks, Scoop, winget, Chocolatey, AUR, nfpm, Snapcraft, Docker multi-arch, Nix (NUR), cosign, checksums, changelog | Its Rust builder cross-compiles with cargo-zigbuild, which cannot link this GUI app for macOS or Linux without SDKs and sysroots. Split/merge builds and the `prebuilt` builder are Pro-only |
| GoReleaser Pro with `builder: prebuilt` | Import binaries from the native matrix, then one YAML drives most publishers | Paid; verify which packaging features (DMG, app bundles, npm, MSI) are Pro-only and current |
| Per-channel tools | `komac` (winget), `choco`, Scoop Excavator, `KSXGitHub/github-actions-deploy-aur`, `snapcore/action-*`, `flatpak-external-data-checker`, `aptly`/`reprepro`, `createrepo_c`, `osc`, `copr-cli`, `dput`, maturin, `npm publish`, `cargo publish`, `docker/build-push-action`, `devcontainers/action`, `mcp-publisher` | More jobs to own, but each is the maintained, canonical tool for its channel |

Recommendation: native matrix + `cargo-packager` for desktop bundles + `nfpm` for Linux packages + one small, idempotent publish job per channel using the tools in the last row. Revisit GoReleaser Pro if the number of publish jobs becomes a maintenance burden; it can replace the brew, scoop, winget, choco, AUR, nfpm, snap and docker jobs in one file.

## 5. One release pipeline, one GitHub Release

```text
git tag v1.2.3 && push
        |
        v
[plan]  read version, generate changelog, create DRAFT GitHub Release
        |
        v
[build matrix, native runners, cargo build --release --locked]
  macos-15 (arm64 + x86_64 cross, lipo universal)
      -> bare binaries with embedded Info.plist, .app, codesign (hardened runtime),
         notarytool submit --wait, stapler, .dmg, .app.zip, tarballs
  windows-latest (x64), windows-11-arm (arm64)
      -> exe, sign (SignPath or Certum), MSI + NSIS (cargo-packager), sign installers,
         MSIX (unsigned for Store, signed for sideload), zip
  ubuntu-22.04 (x64), ubuntu-22.04-arm (arm64)
      -> binary, tarball with desktop/metainfo/icons/AppArmor, nfpm deb/rpm/apk/archlinux
  ubuntu-24.04
      -> source.tar.gz with cargo vendor, PyPI wheels and npm platform packages packed
         from the binaries above (no second compile)
  (optional) freebsd vm
        |
        v
[assemble] SHA256SUMS, minisign/cosign signature, actions/attest-build-provenance,
           upload all assets, PUBLISH the release
        |
        v  on: release published (each job independent, idempotent, re-runnable)
  homebrew-tap     render cask + formula, commit to pulkitxm/homebrew-tap
  scoop            update pulkitxm/scoop-bucket manifest
  winget           komac update Pulkitxm.Orbweave --submit
  chocolatey       choco pack + push
  ms-store         Partner Center submission API with the MSIX bundle
  aur              orbweave-bin (and orbweave) PKGBUILD push
  apt-rpm-apk      aptly/createrepo_c/abuild index, GPG sign, sync to R2
  ppa              debuild -S + dput per series
  obs / copr       trigger source service / copr-cli build
  snap             snapcraft pack (dump plugin) + upload per arch
  flathub          nothing: x-checker-data opens the PR, maintainer merges
  npm              publish platform packages, then meta package (trusted publishing)
  pypi             publish wheels (trusted publishing, attestations)
  crates           cargo publish (trusted publishing)
  docker           buildx amd64+arm64 from release binaries, push Hub + GHCR, cosign
  nix              update version + hashes in flake (PR or direct commit), push to Cachix
  mcp-registry     mcp-publisher publish server.json
  site             bump version.json on orbweave.pulkit.page (install.sh reads latest)
        |
        v
[smoke] matrix that installs from each channel and runs `orbweave --version`
        and `orbweave mcp --self-test` (brew, scoop, winget validate, npm, uvx,
        cargo binstall, mise, docker run, apt from own repo, snap from edge channel)
```

Practical rules for the pipeline:

- Publish to `edge`/`beta` first where the channel has channels (Snap `edge`, npm `next` dist-tag, PyPI pre-release, Homebrew via a `@beta` cask, Docker `:edge`), promote to stable after the smoke job passes.
- Every publish job checks whether the version already exists and exits successfully if so, so any single failed channel can be re-run without touching the others.
- Version-agnostic channels (install.sh, install.ps1, devcontainer Feature, GitHub Action, mise `github:`, ubi, eget, cargo-binstall) need no job at all.
- Channels that auto-update themselves after acceptance (official Homebrew cask via autobump, Flathub via x-checker-data, nixpkgs via r-ryantm, aqua via Renovate, conda-forge via its bot, Scoop Extras via Excavator) should not get a publish job; they only need the release asset naming to stay stable.
- Secrets inventory: Apple API key + Developer ID cert (p12), Windows signing credentials, GPG repo subkey, abuild key, Launchpad GPG key, AUR SSH key, Snapcraft credentials, Chocolatey API key, Partner Center client credentials, winget GitHub token (fork PRs), Docker Hub token, Cachix token, tap/bucket deploy tokens. npm, PyPI, crates.io, GHCR, cosign and the MCP Registry use OIDC and need no stored secrets.

## 6. Tiered rollout

### Tier 1: at launch (all self-serve, all automated, no external approval except winget and Chocolatey, which are submitted on day one because review takes time)

1. GitHub Release with the asset set in 1.1, checksums, signatures, attestations
2. install.sh and install.ps1 on `orbweave.pulkit.page`
3. macOS DMG and `.app.zip`, notarized
4. Homebrew own tap: cask (macOS GUI + CLI) and formula (CLI, Linuxbrew)
5. Windows portable zip, MSI, NSIS installer, all signed
6. winget `Pulkitxm.Orbweave`
7. Scoop own bucket
8. Chocolatey (first moderation starts at launch)
9. `.deb`, `.rpm`, `.apk`, `.pkg.tar.zst` direct downloads
10. Own signed APT and RPM repos on R2 (or Cloudsmith)
11. AUR `orbweave-bin`
12. npm `@pulkitxm/orbweave` with platform optionalDependencies (bun, pnpm, yarn, deno, npx, bunx all ride on it)
13. PyPI wheels (`uvx`, `uv tool`, `pipx`, `pip`)
14. crates.io (`cargo install --locked`) and cargo-binstall metadata
15. mise `github:` backend, ubi, eget, Devbox flake ref (documentation only)
16. aqua registry PR
17. Nix flake with Cachix and a `-bin` output
18. Docker Hub + GHCR multi-arch images
19. devcontainer Feature
20. GitHub Action `setup-orbweave`
21. Official MCP Registry entry

### Tier 2: first one to three months

Flathub, Snap Store (strict), Microsoft Store (MSIX) and the winget msstore source, Ubuntu PPA, OBS home project (or COPR), Debian extrepo and deb-get listings, AUR `-git` and source packages, mise registry short name, asdf plugin, proto plugin, pkgx pantry, official Homebrew cask (as soon as the star thresholds are met), nixpkgs PR opened, E2B / Daytona / Modal templates, MCPB bundle, Docker MCP Catalog, agent plugin marketplaces.

### Tier 3: when demand or a maintainer appears

Debian and Ubuntu official archives, Fedora official, Arch official, openSUSE Factory, Alpine aports, Gentoo GURU, Void, Guix, Solus, FreeBSD ports, MacPorts, homebrew-core (only if the CLI stands alone), Scoop Extras, Pacstall, AppImage with AppImageHub and AM, MSIX sideload with App Installer, conda-forge and pixi, RubyGems binary gems, webi, JSR (SDK only), Mac App Store "Lite" edition, Vercel Sandbox and other cloud template galleries.

### Not recommended

Snap classic confinement (will likely be refused; use strict), Setapp, Go, .NET tool, PowerShell Gallery, Ninite, Termux, full-featured Mac App Store edition.

## 7. Install commands cheat sheet (for the README)

```sh
brew install --cask pulkitxm/tap/orbweave
brew install pulkitxm/tap/orbweave
curl -LsSf https://orbweave.pulkit.page/install.sh | sh
winget install Pulkitxm.Orbweave
scoop bucket add pulkitxm https://github.com/pulkitxm/scoop-bucket && scoop install orbweave
choco install orbweave
npm i -g @pulkitxm/orbweave
bun add -g @pulkitxm/orbweave
pnpm add -g @pulkitxm/orbweave
deno install -g npm:@pulkitxm/orbweave
uvx orbweave
uv tool install orbweave
pipx install orbweave
cargo binstall orbweave
cargo install --locked orbweave
mise use -g github:pulkitxm/orbweave
aqua g -i pulkitxm/orbweave
nix profile install github:pulkitxm/orbweave
yay -S orbweave-bin
sudo snap install orbweave
flatpak install flathub page.pulkit.Orbweave
sudo add-apt-repository ppa:pulkitxm/orbweave
docker run --rm -p 9222:9222 pulkitxm/orbweave
```

```powershell
irm https://orbweave.pulkit.page/install.ps1 | iex
```

## 8. Open questions for the owner

1. Is the owner enrolling in the Apple Developer Program now? Without it, the official cask, a clean DMG first launch, and any Mac App Store option are blocked.
2. Which Windows signing route: SignPath Foundation (free, needs OSS acceptance and their workflow) or a paid Certum/SSL.com certificate?
3. Is a CLI-only `orbweave` that fails on Linux hosts without WebKitGTK acceptable for npm/PyPI/cargo users, or is a headless or CLI-only build worth adding later?
4. Flatpak app ID: `page.pulkit.Orbweave` (domain verified) or `io.github.pulkitxm.Orbweave` (GitHub verified)? The same reverse-DNS ID should be used for the macOS bundle identifier, the `.desktop` file and the metainfo.
5. MSRV policy: holding `rust-version` steady for a while widens distro archive options considerably.
6. FreeBSD: is it a real target? It needs CI on a FreeBSD VM before a port makes sense.

## Sources

- Homebrew Package Acceptance Policy: https://docs.brew.sh/Package-Acceptance-Policy
- Homebrew Acceptable Casks: https://docs.brew.sh/Acceptable-Casks
- Homebrew 5.0.0 (Gatekeeper deprecation): https://brew.sh/2025/11/12/homebrew-5.0.0
- Homebrew 6.0.0: https://brew.sh/2026/06/11/homebrew-6.0.0/
- Flathub requirements: https://docs.flathub.org/docs/for-app-authors/requirements
- Flathub submission: https://docs.flathub.org/docs/for-app-authors/submission
- Tauri Flatpak guide (GNOME runtime and WebKitGTK 4.1): https://v2.tauri.app/distribute/flatpak/
- Snap classic confinement review: https://snapcraft.io/docs/reference/administration/reviewing-classic-confinement-snaps/
- Snap permission requests: https://snapcraft.io/docs/permission-requests
- Microsoft Store, Win32 apps: https://learn.microsoft.com/en-us/windows/apps/distribute-through-store/how-to-distribute-your-win32-app-through-microsoft-store
- Microsoft Store, MSI/EXE submission: https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msi/create-app-submission
- Microsoft Store, MSIX package requirements: https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msix/app-package-requirements
- Microsoft Store, getting started (account types): https://learn.microsoft.com/en-us/windows/apps/publish/get-started
- Windows code signing options: https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options
- Azure Artifact Signing quickstart (individual eligibility): https://learn.microsoft.com/azure/artifact-signing/quickstart
- Scoop buckets: https://github.com/ScoopInstaller/Scoop/wiki/Buckets
- Chocolatey package validator rules: https://docs.chocolatey.org/en-us/community-repository/moderation/package-validator/rules
- Chocolatey status (moderation backlog history): https://status.chocolatey.org
- GoReleaser Rust builder: https://goreleaser.com/customization/builds/rust
- GoReleaser prebuilt builder (Pro): https://goreleaser.com/customization/prebuilt
- GoReleaser Rust and Zig post: https://goreleaser.com/blog/rust-zig/
- dist (cargo-dist) changelog: https://axodotdev.github.io/cargo-dist/changelog
- cargo-packager: https://github.com/crabnebula-dev/cargo-packager
- npm trusted publishers: https://docs.npmjs.com/trusted-publishers
- npm classic token revocation: https://github.blog/changelog/2025-11-05-npm-classic-tokens-revoked-session-based-auth-and-cli-token-management-now-available/
- MCP Registry package types: https://modelcontextprotocol.io/registry/package-types
- MCP Registry quickstart: https://modelcontextprotocol.io/registry/quickstart

## Verification notes

Adversarial pass, 2026-12-24, web sources only, nothing compiled. Labels: CONFIRMED (matches a primary source), WRONG (correction given), UNVERIFIED (no primary source found; treat as an assumption), PRECISION (true but incomplete in a way that changes the plan).

### WRONG

1. Linux build runners (sections 1.3 and 5). `ubuntu-22.04` and `ubuntu-22.04-arm` GitHub-hosted images have been deprecated since 2026-09-17 and become unsupported on 2027-04-17, with brownouts reported from 2027-03-23 (actions/runner-images announcement #14254, echoed in many repos). `ubuntu-latest` moves to 26.04 in November 2026. Correction: keep the glibc 2.35 floor by building inside an `ubuntu:22.04` (or `debian:12`, glibc 2.36) container on `ubuntu-24.04` and `ubuntu-24.04-arm` runners. Do not pin the bare 22.04 runner labels.
2. Microsoft Store browser engine rule (section 3.2, MSIX row). The report says Store policy requires browsers to "use the platform engine". Current Store Policies 7.20 (published 2026-09-15, effective 2026-10-22), section 10.2.1, actually says products that browse the web "must use either the Chromium or the Gecko open-source engine", no more than 2 major versions behind upstream, with proprietary compatibility-affecting components licensable to other browser publishers. WebView2 Evergreen is Chromium-based and auto-updated, so it most likely passes, but that is an interpretation; no certification precedent was found. Mark the Store channel as "likely compliant, confirm with certification".
3. cargo-wix is not WiX 3 only (section 4). Its README says both WiX v3 (Legacy, current default, v3.14.1+) and v4+ (Modern) are supported. The `cargo-wix` row's "WiX 3 only (verify)" is wrong.
4. GoReleaser OSS cask coverage (sections 3.1 and 4). `homebrew_casks` is OSS since v2.10 and supports `binaries`, but the `app` field (the one that installs a `.app` from a DMG) is Pro-only, and `app_bundles` and `dmg` are Pro-only as well. So GoReleaser OSS cannot generate the `.app` cask this report recommends; only a hand-rendered template or GoReleaser Pro can. The claim "Homebrew formula and casks" in the OSS row needs that qualifier.
5. Source link for npm token revocation. The revocation date (December 9, 2025) in the report is right, but the canonical changelog post for the revocation is dated 2025-12-09 (`github.blog/changelog/2025-12-09-npm-classic-tokens-revoked-...`); the 2025-11-05 post covers disabling classic token creation.

### PRECISION (true, but the detail changes the work)

1. Homebrew 6.0.0 (2026-06-11) tap trust. Non-official taps now require explicit trust by default. Installing a fully qualified name (`brew install pulkitxm/tap/orbweave` or `brew install --cask pulkitxm/tap/orbweave`) trusts only that item; `brew tap pulkitxm/tap` followed by a short-name install fails until `brew trust pulkitxm/tap` (or `brew trust --cask pulkitxm/tap/orbweave`). `HOMEBREW_NO_REQUIRE_TAP_TRUST` is deprecated. Keep the README and install.sh on fully qualified names, and document `brew trust` for users who tap first. Source: docs.brew.sh/Tap-Trust.
2. Homebrew 6.0.0 also changed `auto_updates` casks ("gating auto-updates behind opt-in", plus upgrading them when the bundle version is stale). The exact opt-in mechanism was not found; re-check section 1.5's `auto_updates true` advice against `brew help upgrade` on 6.x. UNVERIFIED detail.
3. Homebrew Gatekeeper deadline. Homebrew 5.0.0 said casks failing Gatekeeper in Homebrew/homebrew-cask would be disabled in September 2026, and 6.0.0 said it "remains on track". No source confirmed the disablement actually ran. It applies to the official cask repo, not to third-party taps, but own-tap users still hit Gatekeeper prompts and `--no-quarantine` is deprecated, so Developer ID plus notarization stays effectively mandatory.
4. Homebrew notability thresholds: CONFIRMED in Package Acceptance Policy (30 forks / 30 watchers / 75 stars; 90 / 90 / 225 for a self-submission by the repo owner or a committer whose email domain matches the homepage). Acceptable Casks points to the same shared metrics.
5. npm trusted publishing defaults. Configurations created after 2026-09-03 allow `npm stage publish` by default; direct `npm publish` is an option you must choose; configurations created before 2026-05-20 are publish-only. A staged package needs a maintainer to approve it with 2FA, so a stage-only config breaks hands-off CI. For the fan-out pipeline in section 5, explicitly enable `npm publish` on the config (or accept a manual approval step). Provenance is automatic from public GitHub Actions repos. Dist-tag management is opt-in and off by default, which matters for the `next` dist-tag promotion plan.
6. MSRV per series (section 1.6), resolved. Debian 13 ships rustc 1.85.1, below the 1.88 MSRV, so Debian stable archive builds are blocked until MSRV is lowered or Debian 14. Ubuntu jammy and noble have no 1.88 package but do have versioned `rustc-1.89` and `rustc-1.91` packages, so a PPA can Build-Depend on `rustc-1.89` (or 1.91) on both. Ubuntu 26.04 "resolute" defaults to 1.93. Source: ubuntu.com Rust availability table, packages.debian.org.
7. SignPath Foundation (section 2). The certificate is issued to SignPath Foundation, so Windows shows "SignPath Foundation" as publisher, not the owner. Conditions: OSI license, public repo, no proprietary components, fully automated build from the repo, MFA for all team members, a required attribution line on the project, and (per secondary sources) at least one prior release.
8. Azure Artifact Signing: CONFIRMED. Trusted Signing was renamed Artifact Signing and went GA on 2026-01-12; Public Trust for individuals is limited to the US and Canada. Community Q&A threads also report individual onboarding paused; not confirmed officially.
9. Microsoft Store individual fee: CONFIRMED free since 2025-09-10 in about 200 markets through the new sign-up flow; the legacy flow can still show the old $19 fee. Company accounts still pay $99.
10. Snap: CONFIRMED. Classic categories listed are compilers, debug tools, IDEs, juju helpers, terminal emulators and shells; browsers are not in the list. `browser-support` with `allow-sandbox: true` has auto-connect off and needs a forum request plus manual review (precedents: Dawn, Beeper, Brave, Opera).
11. Flathub: CONFIRMED. Website verification file is `https://pulkit.page/.well-known/org.flathub.VerifiedApps.txt` (HTTPS, redirects followed); `io.github.` is the GitHub-verified prefix and new `com.github.` IDs are refused; simple web wrappers are rejected unless submitted by upstream. Runtime: the Tauri Flatpak guide now uses `org.gnome.Platform` 51 and says it includes all Tauri dependencies; no source listing webkit2gtk-4.1 explicitly in GNOME 50/51 was found (inferred, not confirmed). GNOME 51 drops gcr-3 and libhandy, which this app does not use.
12. MCP Registry: CONFIRMED still in preview. Ownership checks: npm `mcpName`, PyPI and NuGet `mcp-name:` README marker, OCI annotation/label `io.modelcontextprotocol.server.name`. Additions the report misses: a `cargo` registry type now exists (crates.io; `mcp-name:` must be visible text because crates.io strips HTML comments), and MCPB packages must be hosted on GitHub or GitLab releases, the URL must contain "mcp" (the `.mcpb` extension satisfies this), and `server.json` must carry `fileSha256`. MCPB manifests do support a `binary` server type, which resolves the "verify" in section 3.7.
13. mise `github:` backend: CONFIRMED to verify GitHub artifact attestations on public GitHub when present, with options to skip or require them.
14. FreeBSD (section 3.4), resolved. The WebKitGTK port is flavored: depend on `www/webkit2-gtk@41` (GTK 3 + libsoup 3, `libwebkit2gtk-4.1.so`); `@40` and `@60` are the other flavors. Submission is Bugzilla first; Phabricator for some maintainers; GitHub pull requests were declared "experimental, expect additional delay" in the ports CONTRIBUTING file in February 2025.
15. Fedora (section 3.4): CONFIRMED in spirit. Guidelines say packages SHOULD NOT bundle crates; a `cargo vendor` tarball is a last resort, must use `%cargo_vendor_manifest` for bundled Provides, and must not ship `-devel` library subpackages. Reviewers push back on vendoring when system crates are feasible.
16. conda-forge (section 3.5), resolved. A `webkit2gtk4.1` package exists on conda-forge (2.48.x builds), so a Linux GUI under conda/pixi is feasible without the host library, though it lags upstream (2.52 to 2.54 elsewhere).
17. cargo-packager formats: CONFIRMED no RPM (.app, .dmg, .deb, AppImage, pacman, NSIS, MSI). The WiX major version it uses was not stated in the README: UNVERIFIED.
18. dist (cargo-dist): CONFIRMED 0.30.3 on 2025-12-14 and a 0.30.4 crate on docs.rs; no 2026 release found, so "cadence slowed" holds.
19. Nix cheat sheet: `nix profile install` was renamed `nix profile add` in Nix 2.30 (2025-07-07). The old name still works as an alias; prefer `nix profile add github:pulkitxm/orbweave` in new docs.
20. macOS x64: macos-13 Intel runners were retired 2025-12-04; `macos-15-intel` exists until the macOS 15 image retires (around fall 2027). `x86_64-apple-darwin` is now Rust tier 2 with host tools. Cross-compiling x64 on arm64 runners (the report's plan) remains the durable choice.
21. Ubuntu AppArmor userns restriction: CONFIRMED (introduced in 23.10, enforced by default from 24.04). A per-application AppArmor profile with `userns,` is the recommended fix; Ubuntu also ships a generic `bwrap-userns-restrict` profile in `apparmor-profiles`.
22. Chocolatey: no official moderation SLA exists. Verification results usually arrive within a day or two, but packages waiting for maintainer or moderator action sit for weeks, and stale submissions are closed after about 15 days without maintainer progress. "Days to weeks" stands.

### UNVERIFIED (no primary source found in this pass)

- Debian/Ubuntu dependency alternatives and package names in 1.3 (believed correct from distro trackers, not re-checked per release).
- `uap5:AppExecutionAlias`: Microsoft's packaged desktop examples use `uap3:AppExecutionAlias` with `desktop:ExecutionAlias`; uap5 also exists. Check the namespace against the current manifest schema before writing the MSIX manifest.
- GoReleaser Pro gating for npm and MSI publishers.
- Mac App Store sandbox limits as stated (no CLI on PATH, sandbox-inherit helpers only from the app) and App Review risk.
- Vercel Sandbox base image lacking WebKitGTK.
- webi project activity.
- WebView2 bootstrapper size and Windows 10 coverage.
- pkgx, proto, asdf, Pacstall, deb-get, extrepo, Solus, Void and Gentoo GURU review timelines.
- Homebrew 6.0 `auto_updates` opt-in mechanism (see PRECISION 2).
- Whether Homebrew actually executed the September 2026 Gatekeeper disablement (see PRECISION 3).

### Sources checked in this pass

- https://docs.brew.sh/Package-Acceptance-Policy
- https://docs.brew.sh/Acceptable-Casks
- https://docs.brew.sh/Tap-Trust
- https://brew.sh/2025/11/12/homebrew-5.0.0
- https://brew.sh/2026/06/11/homebrew-6.0.0/
- https://learn.microsoft.com/en-us/windows/apps/publish/store-policies (version 7.20, section 10.2.1)
- https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/
- https://learn.microsoft.com/azure/artifact-signing/quickstart
- https://techcommunity.microsoft.com/blog/microsoft-security-blog/simplifying-code-signing-for-windows-apps-artifact-signing-ga/4482789
- https://signpath.org/terms
- https://github.com/volks73/cargo-wix
- https://github.com/crabnebula-dev/cargo-packager
- https://goreleaser.com/customization/homebrew_casks
- https://goreleaser.com/customization/app_bundles/
- https://axodotdev.github.io/cargo-dist/changelog
- https://docs.npmjs.com/trusted-publishers
- https://github.blog/changelog/2025-12-09-npm-classic-tokens-revoked-session-based-auth-and-cli-token-management-now-available/
- https://modelcontextprotocol.io/registry/package-types
- https://docs.flathub.org/docs/for-app-authors/verification
- https://docs.flathub.org/docs/for-app-authors/requirements
- https://v2.tauri.app/distribute/flatpak/
- https://snapcraft.io/docs/reference/administration/reviewing-classic-confinement-snaps/
- https://snapcraft.io/docs/reference/interfaces/browser-support-interface/
- https://ubuntu.com/developers/docs/reference/availability/rust/
- https://packages.debian.org/en/trixie/rustc
- https://www.fedoraproject.org/wiki/Packaging:Rust
- https://reviews.freebsd.org/D45878
- https://lists.freebsd.org/archives/dev-commits-ports-all/2025-February/147462.html
- https://anaconda.org/conda-forge/webkit2gtk4.1
- https://mise.jdx.dev/dev-tools/backends/github.html
- https://nix.dev/manual/nix/2.35/release-notes/rl-2.30
- https://github.blog/changelog/2025-09-19-github-actions-macos-13-runner-image-is-closing-down/
- https://github.com/mitogen-hq/mitogen/issues/1554 (cites actions/runner-images #14254 on ubuntu-22.04 deprecation)
- https://discourse.ubuntu.com/t/understanding-apparmor-user-namespace-restriction/58007
