# Packaging and distribution research

Scope: how to build, sign, bundle, publish and update a Rust desktop browser (wry + tao on the OS webview) that also acts as a CLI and an MCP server, across every channel the owner already uses for quinjet and corvo.

Names used below: `orbweave` is the lowercase binary and package name, `Orbweave` is the display name, and `page.pulkit.orbweave` is the reverse-DNS app id (used as the macOS bundle id, the Linux desktop file id, the GTK application id and the Windows AppUserModelID).

Status of facts: written from public documentation as of mid 2026 plus a read of the owner's existing quinjet release pipeline (`quinjet/.github/workflows/release.yml`, `packages.yml`, `scripts/ppa_source.py`, `packaging/*`). Items marked "verify" are policies or tool states that change often and must be re-checked before relying on them.

---

## 1. The one constraint that shapes everything

quinjet is a static CLI. This project is a GUI app that is also a CLI. That changes four things compared with the owner's existing pipeline:

1. **macOS needs a real `.app` bundle.** Without an `Info.plist` inside a bundle there is no default-browser registration, no URL handling, no stable TCC identity for camera, microphone and screen recording, no notifications, and no Dock identity. A bare binary still runs a tao window, but in a degraded mode.
2. **Linux cannot be static.** wry links WebKitGTK 4.1 (`libwebkit2gtk-4.1.so.0`), GTK 3 and libsoup 3 dynamically. No musl builds. The glibc of the build host becomes the floor, and every package must declare runtime dependencies.
3. **Windows needs two executables.** A browser must be a GUI-subsystem exe (no console flash), and a CLI or stdio MCP server must be a console-subsystem exe. Windows cannot satisfy both from one PE file cleanly.
4. **There is a single-instance process.** The GUI process owns all webviews and Spaces data stores. The CLI and MCP entry points are clients that talk to it over local IPC (Unix socket on macOS and Linux, named pipe on Windows) and start it if it is not running. Packaging must make the CLI findable on PATH and the GUI launchable by the OS.

### 1.1 Binary layout per OS

| OS | GUI | CLI on PATH | How the CLI starts the GUI |
|---|---|---|---|
| macOS | `Orbweave.app/Contents/MacOS/orbweave` | symlink `orbweave` to that same file (brew cask `binary` stanza, or `~/.local/bin/orbweave` from install.sh) | `NSWorkspace openApplicationAtURL` / `open -b page.pulkit.orbweave --args ...`, never as a child process |
| Windows | `%LOCALAPPDATA%\Programs\Orbweave\Orbweave.exe` (`#![windows_subsystem = "windows"]`) | `%LOCALAPPDATA%\Programs\Orbweave\bin\orbweave.exe` (console subsystem) | spawn `Orbweave.exe` detached (`DETACHED_PROCESS`, `CREATE_NEW_PROCESS_GROUP`) |
| Linux | `/usr/bin/orbweave` (same file) | same file | `fork`/`setsid` detached spawn of itself with `--gui`, or D-Bus activation via the `.desktop` file |

Notes:

- On macOS the GUI must be launched through LaunchServices, not as a child of the terminal. TCC attributes permissions to the "responsible process", so a GUI spawned by a shell would ask for camera or screen-recording permission on behalf of Terminal or Claude Code instead of the browser.
- On Windows the two exes live in different directories because `name.exe` and `Name.exe` collide on a case-insensitive filesystem. This is the VS Code pattern (`Code.exe` plus `bin\code`). Both come from one crate: a shared `lib.rs` and two `[[bin]]` targets, the GUI one carrying the subsystem attribute.
- Stdio MCP works with the console exe on all platforms. `orbweave mcp` connects to the running GUI over IPC and launches it hidden (background mode) if needed.

### 1.2 Degraded "bare binary" mode

Channels that only deliver a single executable (npm, PyPI, `cargo install`, cargo binstall, mise, nix on macOS) get the same binary as the bundle, with two mitigations:

- Embed an `Info.plist` into the Mach-O with the linker flag `-sectcreate __TEXT __info_plist Info.plist` (set in `build.rs` via `cargo:rustc-link-arg`). This gives the bare binary a bundle id and the `NS*UsageDescription` strings, so a camera or microphone request does not get the process killed by TCC.
- Ship a subcommand `orbweave app install` that downloads the signed, notarized `.app` zip for the current version from GitHub Releases, verifies the checksum and minisign signature, installs it into `~/Applications` (or `/Applications` when writable), and from then on the bare CLI forwards GUI launches to the bundle. `orbweave doctor` reports which mode is active.

---

## 2. cargo-dist (`dist`) evaluation

dist (axodotdev) is excellent for CLI tools. For this app it is the wrong shape, for structural reasons rather than missing polish.

| Channel or feature | dist support | Fit for this GUI app |
|---|---|---|
| GitHub Releases, matrix CI generation | Yes | Fine, but generated `release.yml` must be hand-edited for bundling and notarization, which defeats `dist generate` regeneration |
| Shell installer (`install.sh`) | Yes | Installs a bare binary into `~/.cargo/bin` style dirs. Does not install a `.app`, `.desktop` file or icons |
| PowerShell installer | Yes | Same: bare exe, no Start menu entry, no default-browser registry |
| Homebrew | Formula only, published to a tap | Wrong: a GUI app on macOS should be a **cask** with `app` and `binary` stanzas |
| npm | One package that downloads the binary at install time | Works, but not the optionalDependencies pattern; owner already has the better pattern |
| MSI | Yes (WiX v3) | Usable, but per-machine MSI is a poor default for a browser; NSIS per-user is better |
| macOS `.pkg` | Yes | Not needed |
| `.app` / `.dmg` | No | Blocking gap |
| macOS signing | Experimental codesign, no notarization flow | Blocking gap |
| Windows signing | SSL.com eSigner only | Narrow |
| Updater | axoupdater, only for dist-installed copies | Doesn't cover bundles |
| cargo binstall | Asset names are binstall-compatible | Fine, but trivially done by hand |
| Build deps (`apt`, `brew`, `choco`) | Yes (`[dist.dependencies]`) | Useful, small |
| Attestations | GitHub artifact attestations | Easy to do directly with `actions/attest-build-provenance` |
| snap, AUR, winget, chocolatey publish, scoop, PyPI, nix, Docker, deb/rpm, PPA | No | All hand-rolled anyway |

Verdict: **do not use dist.** It would cover about a quarter of the channels and produce the wrong artifact on macOS and Windows for the rest. Development pace on dist also slowed noticeably during 2025 (verify current state). The owner already has a hand-rolled pipeline in quinjet that covers every channel on the list. The right move is to fork that pipeline and add a bundling layer.

### 2.1 Bundling layer: cargo-packager

Use **cargo-packager** (CrabNebula, the standalone descendant of the Tauri bundler) for the platform-native bundles only:

- macOS: `app`, `dmg`, with built-in codesign and notarization driven by env vars.
- Windows: `nsis` (per-user, recommended) and `wix` (MSI, optional for enterprise), with a pluggable `sign_command` and WebView2 install modes (download bootstrapper, embed bootstrapper, offline installer, fixed runtime).
- Linux: `deb`, `appimage`, `pacman`. Only `deb` is worth considering; nfpm (already used by quinjet) can replace it.

Config lives in `[package.metadata.packager]` of the app crate. Alternatives considered: `cargo-bundle` (older, lightly maintained, no notarization, no NSIS), the Tauri CLI bundler (tied to Tauri config), and hand-written scripts (`Info.plist` template + `codesign` + `notarytool` + `makensis`). If cargo-packager activity stalls (verify), the hand-written path is roughly 300 lines of shell and is a safe fallback, since every step below is a documented CLI call.

---

## 3. Build matrix (GitHub Actions)

| Target | Runner | Notes |
|---|---|---|
| `aarch64-apple-darwin` | `macos-15` (arm64) | native |
| `x86_64-apple-darwin` | `macos-15` (arm64), cross target | no SDK issues, WKWebView is a system framework; `rustup target add` |
| universal | same job | `lipo -create` both, then bundle, sign, notarize once |
| `x86_64-pc-windows-msvc` | `windows-2025` | native |
| `aarch64-pc-windows-msvc` | `windows-2025` cross, smoke test on `windows-11-arm` | webview2-com ships the static loader for arm64; native arm64 runner for tests |
| `x86_64-unknown-linux-gnu` | `ubuntu-24.04` runner, job `container: ubuntu:22.04` | build inside a 22.04 container to pin the glibc 2.35 floor independently of runner image retirements |
| `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm`, `container: ubuntu:22.04` | native arm, avoids cross-compiling GTK (painful) |

Linux build deps (Ubuntu names): `libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev pkg-config build-essential`. `libxdo` is pulled in by muda for menu accelerators; `appindicator` only if a tray icon ships.

`MACOSX_DEPLOYMENT_TARGET`: 14.0 if Spaces rely on `WKWebsiteDataStore dataStoreForIdentifier:` (wry `with_data_store_identifier`), which is macOS 14+. Supporting 12 or 13 would need a fallback isolation scheme; recommend 14.0 as the floor, with `LSMinimumSystemVersion` set to match and the cask declaring `depends_on macos: ">= :sonoma"`.

Release profile already in the workspace (`lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`) is right. Keep `panic = "abort"` in mind for the updater: it must not rely on unwinding.

Artifact naming (one convention, chosen so binstall, mise and humans all parse it):

```
orbweave-<version>-aarch64-apple-darwin.tar.gz        bare binary (CLI, mise, binstall)
orbweave-<version>-x86_64-apple-darwin.tar.gz
orbweave-<version>-universal-apple-darwin.app.zip     signed + notarized + stapled bundle (ditto)
orbweave-<version>-universal-apple-darwin.dmg         signed + notarized + stapled
orbweave-<version>-x86_64-pc-windows-msvc.zip         portable: Orbweave.exe + bin\orbweave.exe
orbweave-<version>-aarch64-pc-windows-msvc.zip
orbweave-<version>-x86_64-setup.exe                   NSIS per-user installer, signed
orbweave-<version>-aarch64-setup.exe
orbweave-<version>-x86_64-unknown-linux-gnu.tar.gz    bin/, share/applications, share/icons, share/metainfo, completions
orbweave-<version>-aarch64-unknown-linux-gnu.tar.gz
orbweave_<version>_amd64.deb / _arm64.deb             nfpm
orbweave-<version>.x86_64.rpm / .aarch64.rpm          nfpm
SHA256SUMS, SHA256SUMS.minisig, latest.json (updater manifest), sbom.spdx.json
```

Every artifact gets a GitHub build-provenance attestation (`actions/attest-build-provenance`), and the Docker image gets a cosign keyless signature.

---

## 4. macOS

### 4.1 Info.plist

Required keys:

- `CFBundleIdentifier` `page.pulkit.orbweave`, `CFBundleName`, `CFBundleDisplayName`, `CFBundleExecutable` `orbweave`, `CFBundlePackageType` `APPL`, `CFBundleShortVersionString` and `CFBundleVersion` (monotonic, the updater compares this), `LSMinimumSystemVersion` `14.0`, `NSHighResolutionCapable` true, `NSPrincipalClass` `NSApplication`, `LSApplicationCategoryType` `public.app-category.productivity`.
- Icon: `CFBundleIconFile` with an `.icns`. Optionally an `Assets.car` built by `actool` from an Icon Composer `.icon` for the macOS 26 style, with `CFBundleIconName`.
- `CFBundleURLTypes`: one entry `Web site URL` with schemes `http`, `https`; one entry for the app scheme `orbweave` (agent deep links, OAuth callbacks, `orbweave://space/...`). These are what make the app appear in System Settings, Desktop and Dock, Default web browser.
- `CFBundleDocumentTypes`: role `Viewer`, `LSHandlerRank` `Default`, `LSItemContentTypes` `public.html`, `public.xhtml`, `public.url`, `com.apple.webarchive`, plus `public.svg-image`, `com.adobe.pdf` at rank `Alternate`.
- `NSUserActivityTypes` `NSUserActivityTypeBrowsingWeb` (Handoff from iPhone Safari, optional).
- `NSAppTransportSecurity` with `NSAllowsArbitraryLoadsInWebContent` true and `NSAllowsLocalNetworking` true, otherwise WKWebView refuses plain `http://` sites.
- Usage strings (web content will trigger these): `NSCameraUsageDescription`, `NSMicrophoneUsageDescription`, `NSLocationWhenInUseUsageDescription`, `NSLocalNetworkUsageDescription` (macOS 15+ local network privacy, triggered by sites on `192.168.*`), and screen-recording text in docs because ScreenCaptureKit has no plist key.

Handling opened URLs: tao delivers `Event::Opened { urls }` from `application:openURLs:`. LaunchServices guarantees a single instance for bundles, so no lock is needed on macOS.

Setting the default browser: `NSWorkspace setDefaultApplicationAtURL:toOpenURLsWithScheme:completionHandler:` (macOS 12+) for `http` then `https`. The OS shows a confirmation dialog. Expose it as `orbweave default-browser set` and in onboarding.

### 4.2 Code signing and notarization

Needs an Apple Developer Program membership (99 USD/year) and a **Developer ID Application** certificate.

Entitlements (hardened runtime is mandatory for notarization):

```
com.apple.security.device.camera              true
com.apple.security.device.audio-input         true
com.apple.security.personal-information.location true
```

WKWebView does not need `allow-jit`: JavaScriptCore JITs inside Apple's own WebContent XPC process, not in ours. Do not add `disable-library-validation` unless a third-party framework (for example Sparkle) forces it.

Keychain vault: the legacy file-based login keychain via `security-framework` works with no extra entitlement and its ACL is bound to the code signature, which is what makes "agent never sees secrets" work (only the signed browser can read the items). The data-protection keychain plus `keychain-access-groups` requires embedding a Developer ID provisioning profile; worth it later for Touch ID gated items through `LAContext`, not for v1.

CI steps (macOS job, after `lipo`):

1. Import the `.p12` into a temporary keychain (`apple-actions/import-codesign-certs` or plain `security create-keychain` / `security import`).
2. `codesign --force --options runtime --timestamp --entitlements entitlements.plist --sign "Developer ID Application: ..." Orbweave.app` (cargo-packager does this).
3. `ditto -c -k --keepParent Orbweave.app app.zip` then `xcrun notarytool submit app.zip --key AuthKey.p8 --key-id ... --issuer ... --wait`. Use an App Store Connect API key, not an Apple ID password.
4. `xcrun stapler staple Orbweave.app`, re-zip, build the DMG, sign the DMG, notarize and staple the DMG.
5. Verify: `spctl -a -vvv -t exec Orbweave.app` and `codesign --verify --deep --strict`.

`rcodesign` (apple-codesign crate) can do signing and notarization from Linux; useful only if macOS runner minutes become a problem.

Secrets: `APPLE_CERT_P12_BASE64`, `APPLE_CERT_PASSWORD`, `APPLE_API_KEY_P8`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER`, `APPLE_TEAM_ID`.

### 4.3 Homebrew: cask, not formula

A formula builds or installs into the Cellar and is meant for CLIs. A GUI `.app` belongs in a **cask**. Put it in the existing tap: `pulkitxm/homebrew-tap/Casks/orbweave.rb`, so `brew install --cask pulkitxm/tap/orbweave` (and `brew install pulkitxm/tap/orbweave` resolves to the cask when no formula of that name exists).

```ruby
cask "orbweave" do
  version "0.1.0"
  sha256 "..."
  url "https://github.com/pulkitxm/orbweave/releases/download/v#{version}/orbweave-#{version}-universal-apple-darwin.app.zip"
  name "Orbweave"
  desc "Agent-first browser on the system webview"
  homepage "https://orbweave.pulkit.page"
  livecheck do
    url :url
    strategy :github_latest
  end
  auto_updates true
  depends_on macos: ">= :sonoma"
  app "Orbweave.app"
  binary "#{appdir}/Orbweave.app/Contents/MacOS/orbweave"
  zap trash: [
    "~/Library/Application Support/page.pulkit.orbweave",
    "~/Library/Caches/page.pulkit.orbweave",
    "~/Library/HTTPStorages/page.pulkit.orbweave",
    "~/Library/Preferences/page.pulkit.orbweave.plist",
    "~/Library/Saved Application State/page.pulkit.orbweave.savedState",
    "~/Library/WebKit/page.pulkit.orbweave",
  ]
end
```

- `auto_updates true` tells brew the app updates itself, so `brew upgrade` skips it unless `--greedy`. Pick one owner of updates (see section 11); recommended: the app self-updates when installed from the cask, and brew only installs.
- Homebrew has been tightening Gatekeeper rules: `--no-quarantine` is deprecated and unsigned or unnotarized casks are being phased out of the main cask repo during 2026 (verify for third-party taps). Notarization is mandatory in practice.
- Casks are macOS only. Linuxbrew users get the Linux tarball through install.sh, not brew.
- Generate the cask from the release job (port quinjet's `scripts/homebrew_formula.py` and `update_homebrew_tap.sh` to emit a cask).

---

## 5. Windows

### 5.1 WebView2 runtime

- Evergreen WebView2 is preinstalled on Windows 11 and was pushed to Windows 10 (21H2+) by Windows Update. Gaps: some Windows Server, LTSC, N editions, and machines where an admin removed it.
- At startup the GUI calls `GetAvailableCoreWebView2BrowserVersionString`. If it fails, show a native dialog offering to download the Evergreen Bootstrapper (`https://go.microsoft.com/fwlink/p/?LinkId=2124703`, about 2 MB) and run it, then retry.
- NSIS installer: cargo-packager `webview_install_mode = "downloadBootstrapper"` (silent bootstrap only when missing). Do not use the fixed-version runtime: it adds about 150 MB and makes us responsible for Chromium security patches, which is the opposite of the project's premise.
- winget manifest: `Dependencies: PackageDependencies: - PackageIdentifier: Microsoft.EdgeWebView2Runtime`.
- Chocolatey: depend on the community `webview2-runtime` package if it is current (verify), otherwise rely on the in-app check.

### 5.2 Installer shape

- **NSIS, per-user, no admin** (the Chrome and VS Code user-install model). Installs to `%LOCALAPPDATA%\Programs\Orbweave\`, adds `...\bin` to the user `PATH`, creates a Start menu shortcut with AppUserModelID `page.pulkit.orbweave`, registers the uninstaller under `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Orbweave`, and writes the default-browser registration below.
- MSI (WiX) only if enterprise demand appears.
- Portable zip for scoop and install.ps1 `-Portable`.
- Single instance: the GUI takes a named mutex `Local\page.pulkit.orbweave`; a second launch (for example a link click from another app) forwards argv over the named pipe and exits.

### 5.3 Default browser registration

Written by the NSIS installer, and by `orbweave default-browser register` for portable installs (all HKCU, no admin):

```
HKCU\Software\Clients\StartMenuInternet\Orbweave\(Default) = Orbweave
  \Capabilities\ApplicationName, ApplicationDescription, ApplicationIcon
  \Capabilities\URLAssociations\http  = OrbweaveURL
  \Capabilities\URLAssociations\https = OrbweaveURL
  \Capabilities\FileAssociations\.htm, .html, .xhtml, .svg, .pdf = OrbweaveHTML
  \Capabilities\StartMenu\StartMenuInternet = Orbweave
  \DefaultIcon, \shell\open\command = "<path>\Orbweave.exe"
HKCU\Software\RegisteredApplications\Orbweave = Software\Clients\StartMenuInternet\Orbweave\Capabilities
HKCU\Software\Classes\OrbweaveURL\shell\open\command = "<path>\Orbweave.exe" --single-argument %1
HKCU\Software\Classes\OrbweaveHTML\shell\open\command = "<path>\Orbweave.exe" --single-argument %1
HKCU\Software\Classes\orbweave\ (URL Protocol) for the orbweave:// app scheme
```

`--single-argument` (the Chrome convention) stops a crafted URL from being parsed as extra flags. Windows 10 and 11 do not allow setting the default programmatically; open `ms-settings:defaultapps?registeredAppUser=Orbweave`, where recent Windows 11 builds offer a one-click "Set default". Remove all keys on uninstall.

### 5.4 Signing and SmartScreen

- Since 2023, publicly trusted code-signing keys must live in an HSM, so CI signing means a cloud signing service. Since 2024, EV certificates no longer bypass SmartScreen instantly: every new publisher builds reputation over downloads, EV or OV. Maximum certificate validity is shrinking (CA/B Forum reduced it to about 15 months from 2026, verify).
- Options, best first for a solo developer outside the US:
  1. **SignPath Foundation** (free for open-source projects that qualify; signs from GitHub Actions with an origin-verification policy). Best if the repo is public.
  2. **Microsoft Artifact Signing** (formerly Trusted Signing, about 10 USD/month). Cheapest paid option and integrates with `signtool` and GitHub Actions, but individual-developer identity validation has been limited to a few countries (verify whether India is supported now).
  3. **Certum** open-source or standard code signing (cheap, SimplySign cloud key) or **SSL.com eSigner** (cloud key, CI friendly, pricier).
- Sign `Orbweave.exe`, `bin\orbweave.exe`, the NSIS uninstaller and the NSIS setup exe, all with RFC 3161 timestamps.
- Expect SmartScreen "Windows protected your PC" on the first few hundred downloads regardless. winget, scoop and choco installs do not set Mark-of-the-Web on the payload the same way a browser download does, so package-manager installs largely avoid the prompt; the website should lead with `winget install` for that reason.
- Also submit new releases to the Microsoft Defender portal for false-positive review if an unsigned or new build gets flagged.

### 5.5 winget

- Package id `Pulkitxm.Orbweave`. Installer type `nullsoft`, `Scope: user`, `InstallerSwitches: Silent: /S`, both architectures, `UpgradeBehavior: install`, plus the WebView2 dependency.
- Submit with **komac** (`komac update Pulkitxm.Orbweave --version X --urls ... --submit`) from CI using a fine-grained PAT; it opens the PR to `microsoft/winget-pkgs`. The first submission is a manual reviewed PR. quinjet's `scripts/submit_winget.sh` and `winget_manifest.py` are the starting point.
- Validation pipeline runs Defender and URL checks; an unsigned installer can pass but is more likely to be flagged.

### 5.6 Chocolatey

- `packaging/chocolatey/orbweave.nuspec` plus `tools/chocolateyinstall.ps1` using `Install-ChocolateyPackage` with the NSIS setup URL, `-SilentArgs '/S'`, `-Checksum64`, and an uninstall script. Community repository moderation (automated plus human) takes days for the first version and hours later; VirusTotal results are attached automatically.
- NSIS per-user installs under `choco` (which usually runs elevated) land in the admin's profile. For choco only, pass an installer switch that selects per-machine mode (`/ALLUSERS`), or use the portable zip with `Install-ChocolateyZipPackage` and a shim for `bin\orbweave.exe` and a Start menu shortcut for the GUI. Recommended: portable zip under choco.

### 5.7 Scoop

Own bucket repo `pulkitxm/scoop-bucket` (scoop main bucket does not take GUI apps; `extras` does, later):

```json
{
  "version": "0.1.0",
  "description": "Agent-first browser on the system webview",
  "homepage": "https://orbweave.pulkit.page",
  "license": "MIT OR Apache-2.0",
  "architecture": {
    "64bit": { "url": ".../orbweave-0.1.0-x86_64-pc-windows-msvc.zip", "hash": "..." },
    "arm64": { "url": ".../orbweave-0.1.0-aarch64-pc-windows-msvc.zip", "hash": "..." }
  },
  "bin": "bin\\orbweave.exe",
  "shortcuts": [["Orbweave.exe", "Orbweave"]],
  "post_install": "& \"$dir\\bin\\orbweave.exe\" default-browser register --quiet",
  "pre_uninstall": "& \"$dir\\bin\\orbweave.exe\" default-browser unregister --quiet",
  "checkver": "github",
  "autoupdate": { "architecture": { "64bit": { "url": ".../v$version/orbweave-$version-x86_64-pc-windows-msvc.zip" }, "arm64": { "url": ".../v$version/orbweave-$version-aarch64-pc-windows-msvc.zip" } } }
}
```

Scoop installs into versioned dirs with a `current` junction; the default-browser registry must point at `...\apps\orbweave\current\Orbweave.exe`, not the versioned path.

---

## 6. Linux

### 6.1 Runtime dependencies

| Distro | Required | Recommended |
|---|---|---|
| Ubuntu 22.04+, Debian 12+ | `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libsoup-3.0-0`, `glib-networking` (HTTPS fails without it), `libxdo3` | `gstreamer1.0-plugins-good`, `gstreamer1.0-plugins-bad`, `gstreamer1.0-libav` (H.264, YouTube), `libsecret-1-0` + a Secret Service (gnome-keyring or KWallet) for the vault, `xdg-utils` |
| Fedora 39+ | `webkit2gtk4.1`, `gtk3`, `libsoup3`, `glib-networking`, `libxdo` | `gstreamer1-plugins-good`, `gstreamer1-plugins-bad-free`, `gstreamer1-libav` or RPM Fusion, `libsecret` |
| Arch | `webkit2gtk-4.1`, `gtk3`, `libsoup3`, `glib-networking`, `xdotool` | `gst-plugins-good`, `gst-plugins-bad`, `gst-libav`, `libsecret` |

WebKitGTK security updates: Ubuntu and Debian ship upstream WebKitGTK stable releases to supported LTS releases, so the engine stays patched through the OS. This is a real argument in the README: the browser binary itself is small and the engine is maintained by the distro.

Known WebKitGTK runtime quirks to handle in code and document: `WEBKIT_DISABLE_DMABUF_RENDERER=1` for NVIDIA proprietary drivers and some VMs (blank windows), `GDK_BACKEND=x11` fallback on broken Wayland setups. Set the GTK application id to `page.pulkit.orbweave` so Wayland compositors match the window to the desktop file.

### 6.2 Desktop integration files (shipped in every Linux artifact)

`share/applications/page.pulkit.orbweave.desktop`:

```ini
[Desktop Entry]
Type=Application
Name=Orbweave
GenericName=Web Browser
Comment=Agent-first browser
Exec=orbweave %U
Icon=page.pulkit.orbweave
Terminal=false
Categories=Network;WebBrowser;
MimeType=text/html;text/xml;application/xhtml+xml;x-scheme-handler/http;x-scheme-handler/https;x-scheme-handler/orbweave;
StartupNotify=true
StartupWMClass=page.pulkit.orbweave
Actions=new-window;new-private-window;

[Desktop Action new-window]
Name=New Window
Exec=orbweave --new-window

[Desktop Action new-private-window]
Name=New Private Window
Exec=orbweave --private
```

Plus `share/icons/hicolor/{16,32,48,64,128,256,512}x*/apps/page.pulkit.orbweave.png`, `share/icons/hicolor/scalable/apps/page.pulkit.orbweave.svg`, and `share/metainfo/page.pulkit.orbweave.metainfo.xml` (AppStream, so GNOME Software and KDE Discover list it).

Default browser: `xdg-settings set default-web-browser page.pulkit.orbweave.desktop` (works across GNOME, KDE, XFCE), plus `xdg-mime default page.pulkit.orbweave.desktop x-scheme-handler/http x-scheme-handler/https text/html`. Exposed as `orbweave default-browser set`. For tarball installs, `orbweave default-browser register` copies the desktop file and icons into `~/.local/share` and runs `update-desktop-database` and `gtk-update-icon-cache` when present.

Single instance: abstract Unix socket or `$XDG_RUNTIME_DIR/orbweave/ipc.sock`; second launches forward argv and exit.

### 6.3 deb and rpm (direct download and owner's apt/rpm repos)

Use nfpm, as quinjet does (`packaging/nfpm.yaml`), with `depends` and `recommends` from the table, `section: web`, and the desktop, icon and metainfo files. Register as an x-www-browser alternative in `postinst`: `update-alternatives --install /usr/bin/x-www-browser x-www-browser /usr/bin/orbweave 40` and `gnome-www-browser` likewise, removed in `prerm`. The owner's existing signed apt and rpm repos (`packaging/apt`, `packaging/rpm`, `scripts/build_linux_repositories.sh`) can host it unchanged. Drop the apk (Alpine) channel: a glibc binary does not run on musl, and building against Alpine's WebKitGTK is a separate port.

### 6.4 Ubuntu PPA (Launchpad)

Launchpad builds from source with no network. quinjet already solved the hard part:

- `cargo vendor-filterer` (filter to Linux targets to shrink the tarball, dropping windows-sys, objc2 and webview2 crates), strip `.cargo-checksum.json` file lists where needed, and build `--offline --locked` with `source.crates-io.replace-with = "vendored-sources"`.
- Use Ubuntu's versioned toolchains: `cargo-1.91, rustc-1.91` on jammy and noble, `1.93` on resolute (quinjet's `ppa_source.py` table). The workspace's `edition = "2024"` and `rust-version = "1.88"` fit.
- Add to `Build-Depends`: `libwebkit2gtk-4.1-dev, libgtk-3-dev, libsoup-3.0-dev, libjavascriptcoregtk-4.1-dev, libxdo-dev, pkg-config`. Runtime `Depends` come from `${shlibs:Depends}` plus explicit `glib-networking`; `Recommends` lists the gstreamer plugins.
- Series: jammy (22.04), noble (24.04), resolute (26.04). Each is a separate source upload with `~ubuntuNN.04` version suffix.
- Size: vendored source for a wry app is in the 60 to 120 MB range unpacked before filtering; Launchpad accepts it but uploads are slow. Filtering by platform is the main lever. Vendored C sources from `-sys` crates are not an issue because GTK and WebKit `-sys` crates link to system libraries via pkg-config instead of bundling.
- Launchpad builders have limited RAM: `lto = "fat"` with `codegen-units = 1` can exceed it on arm64. Override in `debian/rules` with `CARGO_PROFILE_RELEASE_LTO=thin` if builds OOM.
- Secrets: `LAUNCHPAD_SIGNING_KEY` (GPG), reuse quinjet's `debsign` + `dput` retry loop.

### 6.5 Snap: strict, not classic

The owner's current channel list uses `snap --classic`. Recommend against it for this app:

- Classic confinement needs a manual Snap Store approval and is granted only for specific categories (IDEs, compilers, terminals, build tools, and similar). Web browsers are not one of them; Firefox and Chromium ship strictly confined. A classic request for a browser is likely to be rejected (verify on the forum before investing).
- Classic is also technically worse: a classic snap cannot use the `gnome` content snap for WebKitGTK, so it would have to bundle WebKitGTK and GStreamer (100+ MB) or depend on host libraries, which breaks across distros.

Strict confinement plan:

- `base: core24`, `extensions: [gnome]` (provides GTK 3, WebKitGTK 4.1 and GStreamer through the `gnome-46-2404` content snap, verify exact snap name), `confinement: strict`, `grade: stable`.
- Plugs: `browser-support`, `network`, `network-bind` (MCP streamable HTTP on localhost), `home`, `removable-media`, `audio-playback`, `audio-record`, `camera`, `desktop`, `desktop-legacy`, `wayland`, `x11`, `opengl`, `password-manager-service` (manual connect, needed for the Secret Service vault backend), `screencast-legacy` if recording uses it.
- Apps: `orbweave` (GUI and CLI share the command) with `desktop: share/applications/page.pulkit.orbweave.desktop`, and `common-id: page.pulkit.orbweave`.
- Agents launching `orbweave mcp` from `/snap/bin/orbweave` run inside the same snap, so IPC between CLI and GUI works. The IPC socket must live under `$XDG_RUNTIME_DIR/snap.orbweave/`.
- WebKitGTK's bubblewrap sandbox may not start inside strict confinement; `browser-support` with `allow-sandbox: true` needs store review. Budget a spike; the fallback is disabling the WebKit sandbox inside the snap, which must be called out in the snap description.
- Build with `snapcraft pack` in CI (quinjet's `stage_snap.sh`/`test_snap.sh` pattern), upload with `snapcraft upload --release=stable` using `SNAPCRAFT_STORE_CREDENTIALS`.

### 6.6 AUR `orbweave-bin`

```bash
pkgname=orbweave-bin
pkgver=0.1.0
pkgrel=1
pkgdesc="Agent-first browser on the system webview"
arch=('x86_64' 'aarch64')
url="https://orbweave.pulkit.page"
license=('MIT' 'Apache-2.0')
depends=('webkit2gtk-4.1' 'gtk3' 'libsoup3' 'glib-networking' 'xdotool' 'hicolor-icon-theme')
optdepends=('gst-plugins-good: media playback' 'gst-plugins-bad: media playback' 'gst-libav: H.264 video' 'libsecret: keychain vault')
provides=('orbweave')
conflicts=('orbweave')
source_x86_64=("https://github.com/pulkitxm/orbweave/releases/download/v${pkgver}/orbweave-${pkgver}-x86_64-unknown-linux-gnu.tar.gz")
source_aarch64=("https://github.com/pulkitxm/orbweave/releases/download/v${pkgver}/orbweave-${pkgver}-aarch64-unknown-linux-gnu.tar.gz")
sha256sums_x86_64=('...')
sha256sums_aarch64=('...')
package() {
  cd "orbweave-${pkgver}-${CARCH}-unknown-linux-gnu"
  install -Dm755 bin/orbweave "$pkgdir/usr/bin/orbweave"
  cp -r share "$pkgdir/usr/"
  install -Dm644 LICENSE-MIT "$pkgdir/usr/share/licenses/$pkgname/LICENSE-MIT"
}
```

Publish from CI by rendering PKGBUILD and `.SRCINFO` (`makepkg --printsrcinfo` in an `archlinux` container) and pushing to `ssh://aur@aur.archlinux.org/orbweave-bin.git` with a dedicated SSH key (or the `KSXGitHub/github-actions-deploy-aur` action). Binaries built on glibc 2.35 run fine on Arch's newer glibc. Disable `updater` in this build (section 11).

### 6.7 install.sh on Linux

Downloads the tarball, verifies SHA256 (and minisign when `minisign` is present), installs `bin/orbweave` to `~/.local/bin` (or `/usr/local/bin` as root, same rules as quinjet), installs desktop file and icons into `~/.local/share`, then runs `ldd ~/.local/bin/orbweave | grep 'not found'`. If WebKitGTK is missing it prints the exact command for the detected distro (`apt install libwebkit2gtk-4.1-0 glib-networking ...`, `dnf install webkit2gtk4.1 ...`, `pacman -S webkit2gtk-4.1 ...`) and, with `--with-deps`, runs it via `sudo`. Better advice for apt users: install the `.deb` from the owner's apt repo, which resolves deps.

---

## 7. Cross-platform script installers

Hosted at `https://orbweave.pulkit.page/install.sh` and `/install.ps1` (GitHub Pages with `CNAME`, as quinjet). Fork quinjet's installers; differences:

- **install.sh, macOS**: download `orbweave-<v>-universal-apple-darwin.app.zip`, verify, `ditto -x -k` into `/Applications` if writable else `~/Applications`, remove any previous bundle atomically (`mv` old aside, move new in, delete old), symlink `~/.local/bin/orbweave` to `.../Contents/MacOS/orbweave`, then `open -b page.pulkit.orbweave` unless `--no-launch`. curl does not set the quarantine xattr, but the bundle is notarized anyway, so it opens cleanly either way.
- **install.sh, Linux**: section 6.7.
- **install.ps1**: default to the NSIS setup with `/S` (gets Start menu, PATH, default-browser registry, uninstaller); `-Portable` unpacks the zip to `%LOCALAPPDATA%\Programs\Orbweave` and calls `orbweave default-browser register`. Checks the WebView2 runtime registry key (`HKLM\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}` and the HKCU equivalent) and offers the bootstrapper.
- Both write an install-source marker (`direct`) next to the binary so the updater knows it owns updates.
- Environment knobs as quinjet: `<NAME>_VERSION`, `<NAME>_INSTALL_DIR`, `<NAME>_NO_MODIFY_PATH`, plus `<NAME>_NO_LAUNCH`.

---

## 8. Language package managers (binary carriers)

### 8.1 npm `@pulkitxm/orbweave`

Use the esbuild/biome pattern the owner already runs for quinjet (`npm/quinjet`):

- Wrapper `@pulkitxm/orbweave` with `bin: { "orbweave": "bin/orbweave.js" }` and `optionalDependencies` on `@pulkitxm/orbweave-darwin-arm64`, `-darwin-x64`, `-linux-x64`, `-linux-arm64`, `-win32-x64`, `-win32-arm64`, each with `os` and `cpu` fields and the exact same version.
- The JS shim resolves the platform package, then `spawnSync` or (better, for stdio MCP) `child_process.spawn` with `stdio: "inherit"` and exit-code passthrough. Keep the postinstall fallback that downloads from GitHub Releases when optional deps were skipped (`--no-optional`, some CI setups).
- Windows packages contain both `bin\orbweave.exe` and `Orbweave.exe`; the shim runs the console exe.
- macOS packages carry the bare binary (with embedded Info.plist), and `orbweave app install` fetches the bundle (section 1.2). Shipping the whole `.app` inside the darwin npm package also works (npm preserves the executable bit and adds no quarantine xattr), but keeping all language channels identical is simpler.
- Linux packages: the shim checks for `libwebkit2gtk-4.1.so.0` (via `ldconfig -p`) before exec and prints install guidance instead of a loader error.
- Add `"mcpName": "io.github.pulkitxm/orbweave"` to package.json for the MCP Registry (section 8.6). `npx -y @pulkitxm/orbweave mcp` becomes the copy-paste MCP config for agents.
- Publish with npm trusted publishing (OIDC from GitHub Actions, provenance enabled) instead of a long-lived token.

### 8.2 PyPI `orbweave` (`uvx orbweave`)

maturin with `bindings = "bin"` (the ruff/uv model): one wheel per platform, the binary installed into the environment's scripts dir.

- Tags: `macosx_11_0_arm64`, `macosx_10_12_x86_64` (or one `universal2`; set the deployment target tag to 14.0 if that is the real floor), `win_amd64`, `win_arm64`, `manylinux_2_35_x86_64`, `manylinux_2_35_aarch64`.
- Linux caveat: WebKitGTK is not in the manylinux allowed-library list. Run maturin with `--auditwheel skip` (do not let it vendor WebKitGTK into the wheel) and set `--compatibility manylinux_2_35` from the build container's glibc. The wheel will be installable everywhere glibc is new enough but still needs system WebKitGTK; the binary prints the same guidance as the npm shim. This is a known compromise; document it.
- Do not use `maturin-action`'s manylinux docker images for Linux: they are CentOS-based and lack WebKitGTK 4.1. Build the binary in the `ubuntu:22.04` job, then package the wheel with `maturin build --bindings bin` there, or assemble the wheel from the prebuilt binary (quinjet's `scripts/build_wheels.py` already does the assemble-from-binary approach).
- README must contain `mcp-name: io.github.pulkitxm/orbweave` for MCP Registry ownership.
- Publish with PyPI trusted publishing (OIDC). Check PyPI and npm name availability before choosing `orbweave`.

### 8.3 cargo binstall and cargo install

- `[package.metadata.binstall]` in the app crate, pointing at the bare tarballs: `pkg-url = "{ repo }/releases/download/v{ version }/{ name }-{ version }-{ target }{ archive-suffix }"`, `pkg-fmt = "tgz"` (zip override for Windows), `bin-dir = "{ bin }{ binary-ext }"`. No musl overrides (quinjet has them; the browser cannot run on musl). Also set `[package.metadata.binstall.signing]` with the minisign public key so binstall verifies signatures.
- `cargo install orbweave` needs every workspace crate published to crates.io in dependency order (or the app collapsed into fewer crates), and on Linux needs the `-dev` packages. Document it as the from-source path. Both produce bare binaries; on Windows only the console exe gets installed unless the GUI bin target is also a `[[bin]]` of the published crate (it should be, so `cargo install` installs both `orbweave.exe` and `orbweave-gui.exe`; rename at bundle time).

### 8.4 mise

`mise use -g github:pulkitxm/orbweave` resolves assets from GitHub Releases by OS and arch tokens in the file name; the naming in section 3 matches. Make sure the `.app.zip` and `-setup.exe` assets do not confuse the matcher: mise prefers archives that contain the OS/arch tokens, and the universal `.app.zip` has `apple-darwin` too. Either give the bare tarballs the canonical names (done above) and verify with `mise use github:...@<version>` in CI, or set `asset_pattern` in docs. Later, add the tool to the aqua registry for the `aqua:` backend, which mise prefers and which supports checksum and signature verification.

### 8.5 nix flake

- `packages.default` built from source with `rustPlatform.buildRustPackage` (or crane): `nativeBuildInputs = [ pkg-config wrapGAppsHook3 ]`, `buildInputs = [ webkitgtk_4_1 gtk3 libsoup_3 glib-networking xdotool gst_all_1.gst-plugins-base gst_all_1.gst-plugins-good gst_all_1.gst-plugins-bad gst_all_1.gst-libav ]`. `wrapGAppsHook3` sets `GIO_EXTRA_MODULES` so glib-networking (TLS) and GStreamer plugins are found; without it HTTPS silently fails.
- Install the desktop file and icons into `$out/share` in `postInstall`.
- Darwin: build the same derivation (WebKit is a system framework, no inputs needed beyond the SDK), and assemble `$out/Applications/Orbweave.app` with the Info.plist in `postInstall`. Unsigned, so Gatekeeper treats it like any locally built app, which is fine for nix users.
- Also expose `packages.orbweave-bin` that wraps the release tarball with `autoPatchelfHook` for users who do not want to compile. quinjet's `flake.nix` and `nix.yml` are the template; CI runs `nix flake check` and `nix build` on Linux and macOS.

### 8.6 MCP Registry and agent channels (not in the current channel list, recommended)

Because the product is agent-first, publish a `server.json` to the official MCP Registry (`registry.modelcontextprotocol.io`) under `io.github.pulkitxm/orbweave`, listing the npm package (stdio, `orbweave mcp`), the PyPI package and the OCI image. Ownership is proven by the `mcpName` field, the `mcp-name:` README line and the Docker label `io.modelcontextprotocol.server.name`. Publish with `mcp-publisher` via GitHub OIDC in the release job. Skills: embed them in the binary (`include_dir`) and install with `orbweave skills install --agent claude|codex|cursor`, so they are versioned with the app and no extra channel is needed; optionally also publish a Claude Code plugin marketplace entry.

---

## 9. Docker `pulkitxm/orbweave`

A GUI browser in Docker only makes sense as a **headless agent browser server**: WebKitGTK under a virtual display, MCP over streamable HTTP. That is a genuinely useful artifact (CI agents, remote agents) and it reuses the Linux build.

```dockerfile
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends \
    libwebkit2gtk-4.1-0 libgtk-3-0 libsoup-3.0-0 glib-networking libxdo3 \
    gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav \
    xvfb xauth dbus-x11 fonts-noto-core fonts-noto-color-emoji fonts-liberation2 ca-certificates tini \
 && rm -rf /var/lib/apt/lists/*
COPY --chmod=0755 orbweave /usr/local/bin/orbweave
RUN useradd -m -u 10001 agent
USER agent
ENV WEBKIT_DISABLE_DMABUF_RENDERER=1 GDK_BACKEND=x11
EXPOSE 7777
LABEL io.modelcontextprotocol.server.name="io.github.pulkitxm/orbweave"
ENTRYPOINT ["tini", "--", "xvfb-run", "-a", "-s", "-screen 0 1920x1080x24", "orbweave", "serve", "--headless", "--mcp-http", "0.0.0.0:7777"]
```

- Multi-arch `linux/amd64,linux/arm64` via buildx, staged from the release binaries (no compile in Docker), pushed to Docker Hub `pulkitxm/orbweave` and `ghcr.io/pulkitxm/orbweave`, cosign-signed, with SBOM and provenance attestations (quinjet's `container` job is the template).
- Run with `--shm-size=1g`. WebKitGTK's bubblewrap sandbox needs user namespaces; in Docker either run with a seccomp profile that allows them or disable the WebKit sandbox via env in this image only, documented.
- No OS keychain in a container: the vault falls back to an encrypted file whose key is supplied by a Docker secret or env var. Require an auth token for the MCP HTTP endpoint whenever it binds to a non-loopback address.

---

## 10. Channel summary

| Channel | Artifact consumed | Gets `.app`/installer | Updates owned by | dist covers it | Publish automation |
|---|---|---|---|---|---|
| GitHub Releases | all | yes | n/a | yes | release job |
| brew tap (cask) | `.app.zip` | yes | app (`auto_updates true`) | no (formula only) | render cask, push to `pulkitxm/homebrew-tap` |
| install.sh / install.ps1 | `.app.zip`, tarball, NSIS | yes | app | partial (bare binary) | Pages deploy |
| Ubuntu PPA | vendored source | deb | apt | no | debsign + dput |
| owner apt/rpm repos | nfpm deb/rpm | deb/rpm | apt/dnf | no | existing repo scripts |
| snap (strict) | tarball payload | snap | snapd | no | snapcraft upload |
| AUR `-bin` | tarball | PKGBUILD | pacman helper | no | ssh push |
| winget `Pulkitxm.Orbweave` | NSIS setup | yes | winget / app (both safe, see 11) | no | komac PR |
| chocolatey | portable zip | shim + shortcut | choco | no | `choco push` |
| scoop bucket | portable zip | shim + shortcut | scoop | no | commit to bucket repo |
| npm `@pulkitxm/orbweave` | bare binary | via `app install` | npm | partial (different pattern) | trusted publishing |
| PyPI `orbweave` | bare binary wheel | via `app install` | pip/uv | no | trusted publishing |
| cargo binstall | bare tarball | via `app install` | cargo | naming only | metadata in Cargo.toml |
| cargo install | source | via `app install` | cargo | no | `cargo publish` |
| nix flake | source | `.app` on darwin (unsigned) | nix | no | flake in repo |
| mise `github:` | bare tarball | via `app install` | mise | naming only | none |
| Docker | Linux binary | n/a (headless) | image tag | no | buildx push |
| MCP Registry | npm/PyPI/OCI refs | n/a | n/a | no | `mcp-publisher` |

---

## 11. Auto-update strategy

Principle: **exactly one updater owns each install.** Package managers own their installs; the app owns direct installs.

- Every artifact embeds an install-source value set at packaging time (compile-time env `<NAME>_INSTALL_SOURCE`, or a marker file in the bundle or install dir): `direct`, `brew`, `winget`, `scoop`, `choco`, `snap`, `apt`, `aur`, `npm`, `pypi`, `cargo`, `nix`, `mise`, `docker`.
- `direct` and `brew` (cask with `auto_updates true`) self-update. `winget` installs use the same NSIS installer as direct, so self-update is safe there too, and winget sees the new version in ARP. Every other source disables self-update and `orbweave update` prints the right command (`brew upgrade --cask orbweave`, `scoop update orbweave`, `npm i -g @pulkitxm/orbweave`, `uv tool upgrade orbweave` and so on).
- Nix and Docker never self-update.

Mechanism for self-updating installs (in-house, small, no framework):

1. Manifest `https://orbweave.pulkit.page/updates/<channel>/latest.json` (also attached to the GitHub release): version, `CFBundleVersion`-style build number, per-target URL, SHA256, minisign signature, minimum supported version, release notes URL, rollout percentage.
2. Check on launch and every 6 hours with jitter; respect a staged rollout by hashing a per-install random id against the percentage.
3. Download in the background, verify the minisign signature with an embedded public key (`minisign-verify` crate) and the SHA256.
4. Apply only when safe for a browser: no agent task running (the agent scheduler is the authority), and on quit or via a "Relaunch to update" control. Agents can drive it: `orbweave update status|check|apply` and matching MCP tools, with `apply` refusing while tasks are active unless forced.
5. Platform apply:
   - macOS: unpack the new `.app` next to the current one, verify `codesign --verify --deep --strict` and the team id matches, swap with `rename` (keeping the old bundle as `.Orbweave.app.previous` for rollback), relaunch via LaunchServices. If the bundle dir is not writable (admin-installed in `/Applications` and user is not admin), fall back to a prompt.
   - Windows NSIS installs: run the new signed setup with `/S /UPDATE`, which waits for the running instance to exit; the app quits itself and the installer relaunches it.
   - Windows portable and Linux tarball installs: `self-replace` crate for the binary, then relaunch.
6. Rollback: keep one previous version; `orbweave update rollback`. Crash-on-start detection (two failed launches within 60 seconds of an update) rolls back automatically.

Why not Sparkle: it is the gold standard on macOS (EdDSA appcasts, deltas, UI), but embedding an Objective-C framework in a Rust binary adds signing complexity and covers only one OS. Why not `cargo-packager-updater` or axoupdater: the former is reasonable and can be adopted if the in-house version grows (verify maintenance), the latter only understands dist installs. Updates are less security-critical than for Chromium browsers because the engine is patched by the OS, which keeps this updater simple: no delta updates, no background service, no elevated helper.

Channels: `stable` and `beta` manifests; `orbweave update channel beta`. Nightly builds go to GitHub prereleases only (quinjet's `nightly.yml`).

---

## 12. Recommended pipeline

### 12.1 Repo layout additions

```
packaging/
  macos/Info.plist.in, entitlements.plist, dmg-background.png, AppIcon.icns
  windows/orbweave.nsi or packager config, manifest.xml (DPI awareness, Common Controls v6), app.ico
  linux/page.pulkit.orbweave.desktop, page.pulkit.orbweave.metainfo.xml, icons/
  nfpm.yaml
  snap/snapcraft.yaml
  aur/PKGBUILD.in
  chocolatey/orbweave.nuspec, tools/
  scoop/orbweave.json.in
  homebrew/orbweave.rb.in (cask)
  winget/templates/
  docker/Dockerfile
  npm/orbweave/ (wrapper) + platform package template
  mcp/server.json.in
distribution/install.sh, install.ps1
scripts/ (forked from quinjet: build_ppa_sources.sh, ppa_source.py, build_wheels.py, publish_npm.sh, submit_winget.sh, update_homebrew_tap.sh -> update_cask.sh, stage_snap.sh, build_linux_repositories.sh, benchmark_release.py, benchmark_install.py)
flake.nix
```

### 12.2 Workflows

1. `ci.yml` (every PR): fmt, clippy, tests on macOS arm64, Windows x64, Linux x64 (in `ubuntu:22.04` container). Plus a `package-smoke` job on PRs that touch `packaging/**`: build unsigned bundles for all three OSes and run the smoke tests below.
2. `release.yml` (tag `v*` or quinjet-style version bump job):
   - `version`: bump, tag through Pukbot, as quinjet does.
   - `build-macos`: build both arches, `lipo`, cargo-packager `app` + `dmg`, sign, notarize, staple, verify with `spctl`; also emit the two bare tarballs.
   - `build-windows` (matrix x64, arm64): build both bins, sign exes, build NSIS setup, sign setup, zip portable; smoke test on `windows-2025` and `windows-11-arm`.
   - `build-linux` (matrix x64 on `ubuntu-24.04`, arm64 on `ubuntu-24.04-arm`, both `container: ubuntu:22.04`): build, assemble tarball with `share/`, nfpm deb and rpm, smoke test under `xvfb-run` (launch, open `https://example.com` over IPC, screenshot, quit).
   - `checksums-and-sign`: `SHA256SUMS`, minisign signature, SBOM (`cargo cyclonedx` or syft), build-provenance attestations, `latest.json` updater manifests.
   - `github-release`: create the release as draft, upload everything, publish only after all smoke tests pass.
3. `packages.yml` (on `release: published`, each job independent and retryable, quinjet pattern): cask to tap, scoop bucket commit, winget via komac, chocolatey push, snap upload, AUR push, PPA upload (separate job, from source), apt/rpm repo deploy, npm publish (platform packages first, wrapper last), PyPI publish, crates.io publish, Docker buildx push + cosign, MCP Registry publish, Pages deploy of install scripts and update manifests.
4. `nix.yml`: `nix flake check` and `nix build` on Linux and macOS.
5. `published.yml` (post-release verification, already exists in quinjet): fresh-VM install from every channel and run `orbweave --version` and `orbweave doctor --json`, catching broken channels within an hour.

### 12.3 Secrets

Apple: `APPLE_CERT_P12_BASE64`, `APPLE_CERT_PASSWORD`, `APPLE_API_KEY_P8`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER`, `APPLE_TEAM_ID`. Windows signing: SignPath or Artifact Signing credentials. Updates: `MINISIGN_SECRET_KEY`, `MINISIGN_PASSWORD`. Channels: tap and bucket push via a GitHub App token (quinjet uses `create-github-app-token`), `WINGET_PAT` for komac, `CHOCOLATEY_API_KEY`, `SNAPCRAFT_STORE_CREDENTIALS`, `AUR_SSH_PRIVATE_KEY`, `LAUNCHPAD_SIGNING_KEY`, apt/rpm repo GPG key, `DOCKERHUB_TOKEN`. npm, PyPI, crates.io (trusted publishing where supported) and MCP Registry use OIDC, no stored tokens. Keep signing secrets in GitHub environments with required reviewers.

### 12.4 Rollout order

1. **v0.1 (dogfood)**: GitHub Releases, signed and notarized macOS `.app`/DMG, install.sh and install.ps1, brew cask, Linux tarball + deb, Windows NSIS + portable zip, self-updater. This covers the owner's own machines and early users.
2. **v0.2 (agent reach)**: npm and PyPI (these are how agents' MCP configs install it), MCP Registry, cargo binstall and crates.io, mise, Docker headless image.
3. **v0.3 (breadth)**: winget, scoop, chocolatey, AUR `-bin`, owner apt/rpm repos, nix flake.
4. **v0.4 (hard ones)**: Ubuntu PPA (vendoring plus Launchpad memory limits) and strict snap (sandbox spike, `password-manager-service` review).

Windows code-signing should be in place before winget and chocolatey submissions, because unsigned GUI installers attract Defender flags and moderator pushback.

---

## 13. Benchmarking plan for distribution

The browser's pitch is "tiny and light", so packaging gets its own measured budgets, tracked per release by porting quinjet's `scripts/benchmark_release.py` and `benchmark_install.py` and failing CI on regressions.

| Metric | How measured | Initial budget |
|---|---|---|
| Stripped binary size per target | `stat` in each build job | macOS universal under 20 MB, single-arch under 10 MB, Windows exe under 10 MB, Linux under 12 MB |
| Download size per artifact | release asset sizes | `.app.zip` under 12 MB, NSIS setup under 8 MB, tarball under 6 MB |
| Installed footprint | `du -sh` after install from each channel | under 30 MB on every channel |
| Install time per channel | `hyperfine --runs 5` on fresh runner (brew cask, install.sh, winget, scoop, npm, uvx, binstall, snap, deb) | under 15 s excluding network, report network separately |
| First launch to window visible | timestamp from process start to first `Event::Resumed` plus first frame, including Gatekeeper first-launch assessment on macOS | under 500 ms warm, under 1.5 s first launch after install |
| CLI cold start (`orbweave --version`, `orbweave mcp` handshake) | `hyperfine` | under 20 ms for `--version`, under 150 ms MCP initialize round trip with GUI already running |
| Update download and apply | updater e2e test from N-1 to N | under 10 s apply, zero data loss in Spaces |
| CI release wall time | workflow run duration | under 45 min tag to all channels published |
| Linux dependency closure | `apt-get install --simulate` size of the deb's deps on a minimal 24.04 | report only (WebKitGTK is the bulk; this is the honest "real" size on Linux) |

Comparisons worth publishing (same machine, same measurement scripts): download size and installed size against Arc, Chrome, Firefox, Brave, Zen, and other webview-based shells, plus idle RAM and CPU (owned by the performance track, measured here only at install time).

---

## 14. Open questions and risks

1. Name: check availability on crates.io, npm (`@pulkitxm/orbweave` is safe, but the unscoped PyPI name and snap name are first-come), PyPI, Snap Store, AUR, winget, chocolatey, Docker Hub, and the `orbweave.pulkit.page` subdomain before committing.
2. Windows signing vendor depends on the owner's country and whether the repo is open source (SignPath free tier needs a public OSS repo).
3. Snap: strict confinement needs a WebKit sandbox spike; classic is likely to be refused for a browser.
4. macOS floor: 14.0 is driven by per-Space `WKWebsiteDataStore` identifiers; confirm with the Spaces design.
5. Linux arm64 PPA builds may OOM with fat LTO; thin LTO override in `debian/rules`.
6. Mac App Store and Microsoft Store are out of scope: App Sandbox conflicts with the local MCP server, background agents and the CLI symlink. MSIX could be revisited later for the Store, but not for v1.
7. Flatpak (Flathub) is not on the list but is the most natural Linux GUI channel (GNOME runtime ships WebKitGTK). The blocker is agent access: the CLI and MCP server run inside the sandbox, so external agents would need `flatpak run --command=orbweave page.pulkit.orbweave mcp`. Worth a later look.
