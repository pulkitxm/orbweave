# Backup, sync and cloud integration: research report

Labels used below: **[verified]** means I checked it on a test Mac or in crate source. **[documented]** means it comes from a vendor doc or the crate's README. **[believed]** means it is standard, documented behavior I did not test here and should be confirmed on that OS.

## 0. Findings that drive the design

1. **wry gives one portable way to export sessions: its cookie API.** `WebView::cookies()`, `cookies_for_url()`, `set_cookie()` and `delete_cookie()` are in `wry-0.58.2/src/lib.rs:2164-2191`. They return `cookie::Cookie<'static>` (cookie 0.18.4) on all three backends, and that includes the HttpOnly flag [verified]:
   - `wkwebview/mod.rs:1199` (`isHTTPOnly`)
   - `webview2/mod.rs:1760` (`IsHttpOnly`)
   - `webkitgtk/mod.rs:1093` (`is_http_only`)

   SameSite and expiry, including session expiry, are mapped too. The `Partitioned` (CHIPS) attribute is not mapped, so it is lost on round trip.
2. **localStorage, IndexedDB and service worker registrations have no wry API.** The only way to back them up is to copy the webview data directory while nothing is using it. That copy is same-OS only, and on Windows it is effectively same-machine only (see 1.3).
3. **Space isolation per platform** [verified in source]:
   - **macOS:** `with_data_store_identifier([u8;16])` maps to `WKWebsiteDataStore::dataStoreForIdentifier`. This needs macOS 14 or later; older versions silently fall back to `defaultDataStore` (`wkwebview/mod.rs:285-310`), so there is no isolation below macOS 14. wry also exposes `fetch_data_store_identifiers` and `remove_data_store`. Removal returns `Error::DataStoreInUse` while the store is open (`wkwebview/mod.rs:1422-1475`).
   - **Windows:** `WebContext::new(Some(dir))` sets the user data folder (`webview2/mod.rs:336-394`). `with_profile_name()` sets a WebView2 profile, so one data folder can hold many profiles in one browser process (`webview2/mod.rs:460`).
   - **Linux:** `WebContext::new(Some(dir))` uses **the same directory for both `base_data_directory` and `base_cache_directory`**. It also stores cookies as a **plaintext** Mozilla-format text file at `<dir>/cookies` (`webkitgtk/web_context.rs:32-47`). So the Linux backup has to filter cache subdirectories out of the data directory.
4. **Each space's backup has two layers:**
   - A portable layer of JSON plus cookies, restorable on any OS.
   - A native storage snapshot, restorable only on the same OS, and on Windows best on the same machine.

## 1. What to back up, per space

### 1.1 Eligibility tiers

| Tier | Data | Source | Encrypted | Portable across OS |
|---|---|---|---|---|
| A, always | App settings, keybindings, search engines, theme, per-site zoom, site permission decisions (owned by our app, because the wry permission handlers are ours), agent/MCP config (allowlists only, never tokens) | Our own JSON/TOML | Optional (settings-only exports can be plaintext) | Yes |
| A, always | Spaces (id, name, icon, color/gradient, order), pinned tabs, folders, favorites, tab groups, split views, Little-Arc-style rules | Our `spaces.json` | Optional | Yes |
| B, opt-in, default on | Open session: unpinned tabs (URL, title, group, last-active time). The back/forward list is not available through wry, so we only keep the current URL. | Our session file | Yes | Yes |
| B, opt-in | History, downloads list (metadata only), reading list/notes | Our SQLite, snapshot via `rusqlite` backup API or `VACUUM INTO` so we get a consistent copy while it is live | Yes | Yes |
| C, opt-in, "include logins" | Cookies, including HttpOnly and session cookies | wry `cookies()` per space, needs one live (possibly hidden) webview in that space | **Mandatory** | Yes, re-injected via `set_cookie` |
| C, opt-in | Site storage: localStorage, IndexedDB, Origins, SW registrations, HSTS | Cold copy of the native data dir (paths below) | **Mandatory** | No, same OS only |
| Never | Caches, crash dumps, logs, incognito/ephemeral spaces, downloaded files, keychain secrets, the backup key itself, DRM state (MediaKeys), ITP/tracking statistics, sessionStorage | | | |

### 1.2 macOS (WKWebView) native paths

On a test Mac (macOS 27.2) I confirmed the layout `~/Library/WebKit/<bundle-id>/WebsiteDataStore/<uuid-lowercase>/` [verified].
- An unbundled dev binary uses its executable name in place of `<bundle-id>`; I saw entries such as `~/Library/WebKit/webprobe/`.
- The default (non-identifier) store is `~/Library/WebKit/<bundle-id>/WebsiteData/`, with cookies under `~/Library/HTTPStorages/<bundle-id>`.

Subdirectories I found in every one of 467 stores on that Mac [verified]:
- Cookies/Cookies.binarycookies
- LocalStorage
- IndexedDB
- Origins/<salted-hash>/<hash>/{LocalStorage, CacheStorage, ...}
- HSTS/HSTS.plist
- NetworkCache/Version 17
- CacheStorage
- MediaCache
- MediaKeys
- MediaKeysHashSalts
- DeviceIdHashSalts
- ResourceLoadStatistics (observations.db, pcm.db)
- AlternativeServices (sqlite)
- EnhancedSecurity
- JavaScriptCoreDebug
- ResourceMonitorThrottler
- SearchHistory

One store I measured was 4.3 MB including caches.

- **Include:** `Cookies/`, `LocalStorage/`, `IndexedDB/`, `Origins/` (excluding any `CacheStorage` inside it), `HSTS/`, `DeviceIdHashSalts`.
- **Exclude:** `NetworkCache/`, `MediaCache/`, `CacheStorage/` (the service worker Cache API: offline caches that are often large and regenerable; make it opt-in), `JavaScriptCoreDebug/`, `AlternativeServices/`, `ResourceMonitorThrottler/`, `ResourceLoadStatistics/`, `MediaKeys*`, `SearchHistory`, and any `*-shm` files.
- **Copy rule:** copy the main sqlite file together with its `-wal`, and only while the store is closed.
- **Service worker registrations:** I saw no `ServiceWorkers` folder, probably because nothing here registered one. Where WebKit puts them under `Origins/` is unverified.
- **When to snapshot:** at app launch before any webview of that space is created, or after all of that space's webviews are dropped. The WebKit network process may keep files open briefly after that; probing `remove_data_store` gives a reliable "in use" signal but is destructive, so do not use it as a test.
- **Restore:** writing the directory back under a new UUID should work but is untested. Origins hashes are salted by `Origins/salt` inside the same directory, so the salt travels with the copy.

### 1.3 Windows (WebView2) native paths

- The default data folder is `<exe>.WebView2\` next to the executable [documented, Microsoft Learn "user data folder"]. Use an explicit folder instead, for example `%LOCALAPPDATA%\<App>\WebView2`.
- Data goes under `EBWebView\` ("Embedded Browser"). Each profile gets its own folder, and `CoreWebView2Profile.ProfilePath` gives the exact path at runtime [documented]. My expectation is `EBWebView\<ProfileName>\` [believed]; read `ProfilePath` through webview2-com to be sure.
- **Include** (standard Chromium names) [believed]: `Network\Cookies`, `Network\TransportSecurity`, `Local Storage\leveldb`, `IndexedDB\`, `Service Worker\Database\`, `File System\`, `WebStorage\`, `Preferences`, and the top-level `Local State`.
- **Exclude:** `Cache\`, `Code Cache\`, `GPUCache\`, `DawnCache\`, `GrShaderCache\`, `ShaderCache\`, `Service Worker\CacheStorage\`, `Service Worker\ScriptCache\`, `Crashpad\`, `BrowserMetrics*`, `Safe Browsing\`, `component_crx_cache\`.
- **Caveat:** Chromium encrypts cookie values with a key stored in `Local State` (`os_crypt.encrypted_key`), and that key is wrapped with DPAPI for the current user and machine. A data-folder copy restored on another machine or user account will most likely be logged out, while localStorage and IndexedDB still survive. This follows from Chromium's design and was not tested with WebView2. It is why the API cookie export (tier C) is the primary session-backup mechanism everywhere.

### 1.4 Linux (WebKitGTK) native paths

- Set `<dir>` yourself, for example `$XDG_DATA_HOME/<app>/spaces/<uuid>`. Note that wry also puts the cache in that same directory.
- **Include** [believed, verify on 4.1/6.0]: `cookies` (plaintext text file: keep it at mode 0600), `localstorage/`, `databases/indexeddb/`, `serviceworkers/`, `hsts/`, `deviceidhashsalts/`, and `storage/` (the per-origin storage of newer WebKitGTK).
- **Exclude:** `WebKitCache/`, `CacheStorage/`, `itp/` or `resourceloadstatistics/`, and anything matching `*Cache*`.
- **Simpler alternative:** skip the native snapshot on Linux and rely on the cookie API plus tier A/B.

### 1.5 How restored sessions behave

Restored cookies may still be rejected: some sites bind sessions to IP, user agent or device. Chrome's Device Bound Session Credentials do not apply to WebKit or WebView2 in the same way, but sites may invalidate the session anyway. Present this in the UI as "restores logins where sites allow it".

## 2. Encryption

All three options compile into a minimal stripped release binary (`opt-level="s"`, LTO, strip, panic=abort) on macOS arm64. I measured each one against a 286,048-byte baseline [verified]:

| Option | Binary delta | Format | Notes |
|---|---|---|---|
| `age = { version = "0.13.0", default-features = false }` | +50 KB (336,080 B) | Standard `.age` file, can be decrypted with the `age`/`rage` CLI | Streaming STREAM construction in 64 KiB chunks (`primitives/stream.rs:22`). Has scrypt passphrase and X25519 recipients. Pulls i18n-embed, fluent and rust-embed, plus ml-kem/hpke/p256, which means many crates and a longer compile. Passphrase recipients cannot be mixed with others (`EncryptError::MixedRecipientAndPassphrase`, `native/scrypt.rs:96`). |
| `chacha20poly1305 = "0.11.0"` + `argon2 = "0.6.0"` | +33 KB (319,248 B) | Our own format | Smallest. We would have to design streaming and chunking ourselves, which risks nonce or truncation bugs. |
| `orion = "0.18.2"` | +33 KB (319,280 B) | Our own format | Argon2id plus XChaCha20-Poly1305 with a `streaming` module. Smaller ecosystem. |

**Recommendation: age 0.13.** A user can recover a backup without our app, and the format is audited and streaming; this outweighs the 17 KB extra.

The key scheme has three parts:
- **Backup key:** on first enable, generate an X25519 identity and store it in the OS keychain. Every archive is encrypted to its recipient, so no passphrase prompt is needed for automatic backups.
- **Recovery kit:** a file `recovery.age` holding that identity, encrypted with the user's passphrase (scrypt; age calibrates the work factor, and `set_work_factor` exists). It sits next to the backups in the cloud folder. On a new machine the user enters the passphrase, which unlocks the identity, which decrypts the archives. Changing the passphrase only rewrites `recovery.age`.
- **Memory hygiene:** use `secrecy 0.10.3` and `zeroize 1.9.2` for in-memory secrets.

**Keychain storage:**
- Use `keyring = "4.2.0"`. Its default `v1` feature enables `apple-native-keyring-store/keychain`, `windows-native-keyring-store` and `zbus-secret-service-keyring-store` [verified, keyring Cargo.toml]. `5.0.0-alpha.1` came out today, so avoid it.
- If you want finer control, use `keyring-core 1.1.0` with only the store crates you need: `apple-native-keyring-store 1.0.3`, `windows-native-keyring-store 1.1.0`, and `dbus-secret-service-keyring-store 1.1.0` or `zbus-secret-service-keyring-store`.
- The README of apple-native-keyring-store says the `protected` store (iCloud Keychain sync, biometrics) needs a code-signed app with a provisioning profile; otherwise it fails with error -34018 [documented]. So we use the legacy `keychain` store, which works unsigned.
- On Linux, Secret Service may be missing (minimal window managers, headless machines). Fall back to asking for the passphrase each session.

## 3. Archive format and snapshots

These deltas are against the same baseline [verified]:
- `tar 0.4.47` + `zstd 0.14.6` (default-features off): +397 KB, because it compiles in the C libzstd.
- `zip 9.10.1` with only `deflate-flate2-zlib-rs`: +182 KB.
- The zip crate's defaults pull in aes, bzip2, lzma, zopfli and zstd, so always set `default-features = false`.

**Recommendation:** produce `tar` → `zstd` level 3 → `age` as one stream, with no temp plaintext on disk. That gives a better ratio and pure streaming, and random access does not matter for encrypted backups. If 400 KB is too much for the size budget, use zip+deflate inside age, or put the zstd backup code behind a cargo feature.

Layout, with one folder per device so there are no write conflicts:

```
<Target>/<AppName>/
  recovery.age
  devices/<device-uuid>/device.json             (name, OS, app version)
  devices/<device-uuid>/backups/<space-uuid>/<UTC-ts>-<kind>.tar.zst.age
  devices/<device-uuid>/backups/index.json      (ts, kind, size, blake3, format version; no space names)
  sync/<device-uuid>.json                       (settings journal, see section 6)
```

- `kind` is `settings`, `session` or `storage`. Space names and URLs live only inside the encrypted archives.
- **Writes:** write to `name.partial`, fsync, then rename in the same directory (`tempfile 3.27.0` or `atomic-write-file 0.3.1`). Never keep live SQLite or LevelDB files inside a cloud folder.
- **Incremental:** hash every included file with `blake3 1.8.9` and skip the snapshot if the manifest is unchanged. Snapshots are small (KB for A/B, a few MB for C), so take full snapshots with deduplication by skipping, rather than deltas. If real deduplication is ever needed, `rustic_core 0.14.0` (restic format) is available, but it is heavy; I do not recommend it for v1.
- **Retention:** keep the last 10 snapshots, plus 7 daily, 4 weekly and 6 monthly, per space and per kind. Always take an automatic "pre-restore" snapshot before any restore.
- **Schedule:** settings on change (debounced 30 s). Session on quit and hourly. Storage at launch (cold) at most once a day.

## 4. Cloud targets

The folder approach is the main mechanism: the user picks any folder, and we only suggest detected ones.

| Provider | macOS | Windows | Linux |
|---|---|---|---|
| iCloud Drive | `~/Library/Mobile Documents/com~apple~CloudDocs/` [verified it exists here]. Per-app containers `TEAMID~bundle~id` need entitlements, so use the CloudDocs root. | `%USERPROFILE%\iCloud Drive` is the default per Apple's guide; it can be moved in iCloud for Windows 14+ [documented]. Also check `%USERPROFILE%\iCloudDrive` [believed, varies by version]. | None |
| OneDrive | `~/Library/CloudStorage/OneDrive-Personal`, `OneDrive-<Org>` [believed] | Env vars `OneDrive`, `OneDriveConsumer`, `OneDriveCommercial`; registry `HKCU\Software\Microsoft\OneDrive\Accounts\{Personal,Business1..}\UserFolder` [believed] | None official (rclone/abraunegg client: user picks the folder) |
| Dropbox | `~/.dropbox/info.json` [documented] → `{"personal":{"path":...,"host":...,"is_team":...,"subscription_type":...},"business":{...}}`. Newer clients live under `~/Library/CloudStorage/Dropbox*` | `%APPDATA%\Dropbox\info.json` or `%LOCALAPPDATA%\Dropbox\info.json` [documented] | `~/.dropbox/info.json` [believed] |
| Google Drive | `~/Library/CloudStorage/GoogleDrive-<account>/My Drive` [believed] | Virtual drive (default `G:\My Drive`). Detect by scanning drive letters for `My Drive` [believed] | gvfs `google-drive:` (avoid for writes) or rclone |
| Box | `~/Library/CloudStorage/Box-Box` [believed] | `%USERPROFILE%\Box` [believed] | None |
| Nextcloud/ownCloud | `~/Nextcloud` | `%USERPROFILE%\Nextcloud` | `~/.config/Nextcloud/nextcloud.cfg` (`N\Folders\M\localPath=`) [believed] |
| Others | | | `~/pCloudDrive`, `~/MEGA`, rclone FUSE mounts (`fuse.rclone` in `/proc/self/mountinfo`), Syncthing folders |

**Generic detection, most robust first:**
- **macOS:** list `~/Library/CloudStorage/*` (each File Provider domain appears as `<Provider>-<account>`), plus the fixed iCloud path. This machine's `CloudStorage` folder is empty, so the naming patterns above are unverified here.
- **Windows:** enumerate Cloud Files sync roots with `StorageProviderSyncRootManager::GetCurrentSyncRoots()` (`windows 0.101.0`), or read the registry at `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager\*\UserSyncRoots`. This covers OneDrive, iCloud, Dropbox and Box. Google Drive is a virtual drive and probably not covered [believed].
- **Then:** use the provider-specific hints in the table, and always offer "choose folder".

**iCloud and File Provider caveats:**
- On macOS, accessing `CloudStorage` or iCloud Drive may trigger a one-time privacy (TCC) consent prompt; I did not check whether a usage-description key is needed. Handle `EPERM`.
- Files may be "dataless" (`SF_DATALESS` in `st_flags`). Reading them blocks until downloaded, so list backups from metadata and `index.json` only.
- A `.nosync` suffix excludes a path from iCloud sync.
- Write one archive file per snapshot rather than many small files.

**CloudKit / NSUbiquitousKeyValueStore:**
- These need iCloud entitlements with an embedded provisioning profile.
- Apple's Developer ID page says apps outside the App Store need a Developer ID provisioning profile for CloudKit [documented]. Whether key-value storage works under Developer ID is unclear from Apple's tables and older forum threads.
- Unsigned or ad-hoc builds cannot use either.
- KVS limits are 1 MB / 1024 keys, and there is no Windows or Linux support (only CloudKit Web Services with an Apple ID sign-in).
- **Verdict:** use folders in v1. Consider CloudKit only once the app is Developer ID signed with a team, and even then only for macOS settings.

**Remote non-folder targets** (behind a cargo feature, `remote-backup`):
- `opendal 0.60.0` with `default-features = false` and only `services-s3`, `services-webdav` and optionally `services-dropbox`, `services-onedrive`, `services-gdrive`. It pulls in tokio and reqwest, which is heavy.
- Lighter: `rusty-s3 0.12.0` (sans-IO request signing) with `ureq 3.6.0`, plus a hand-written WebDAV PUT/PROPFIND. Or `reqwest_dav 0.4.0`, which also needs tokio.
- Zero-cost option: if `rclone` is on PATH, shell out to `rclone copyto` to reach 70+ backends.
- Keep remote credentials in the keyring, never in backups.

## 5. Importing from other browsers

Read SQLite databases through a temp copy of the db plus its `-wal`, or open them with `?immutable=1`, because they are locked while the browser runs. Use `rusqlite 0.44.0` with the `bundled` feature. Timestamps differ per browser:
- Chromium: microseconds since 1601-01-01.
- Firefox: PRTime, microseconds since 1970.
- Safari: CFAbsoluteTime, seconds since 2001-01-01.

| Source | Location | Format |
|---|---|---|
| Chrome | macOS `~/Library/Application Support/Google/Chrome/`; Windows `%LOCALAPPDATA%\Google\Chrome\User Data\`; Linux `~/.config/google-chrome/` | Profiles are `Default` and `Profile N` [verified]. Names come from `Local State` → `profile.info_cache.<dir>.name` [verified]. `Bookmarks` is JSON (`roots.{bookmark_bar,other,synced}.children[]`, `type: url/folder`); the file is absent when a profile has no bookmarks [verified]. `History` SQLite has table `urls(url,title,visit_count,typed_count,last_visit_time,...)` [verified] plus `visits`. Edge, Brave (`BraveSoftware/Brave-Browser`) and Vivaldi use the same layout. |
| Arc | macOS `~/Library/Application Support/Arc/StorableSidebar.json`; Chromium profiles under `.../Arc/User Data/`. Windows `%LOCALAPPDATA%\Packages\TheBrowserCompany.Arc_*\LocalCache\Local\Arc\` | The format is undocumented. The arc-export parser uses: `sidebar.containers[]`, the container with key `global`, then `.spaces[]` (`title`, `newContainerIDs` where a `"pinned"` or `"unpinned"` marker is followed by a container id), and `.items[]` (`id`, `parentID`, `title`, `data.tab.savedURL`, `data.tab.savedTitle`). Folders are items without `data.tab`. Arc is not installed here, so this is unverified locally. |
| Safari | `~/Library/Safari/` [verified]: `Bookmarks.plist` (binary plist: `Children`, `WebBookmarkType`, `URLString`, `URIDictionary.title`), `History.db` (`history_items`, `history_visits`) [verified schema]. Safari 17+ profiles live under the Safari container [believed]. | Needs Full Disk Access (TCC). Use `plist 1.11.0`. |
| Firefox | macOS `~/Library/Application Support/Firefox/`, Windows `%APPDATA%\Mozilla\Firefox\`, Linux `~/.mozilla/firefox/` (also snap `~/snap/firefox/common/.mozilla/firefox`, flatpak `~/.var/app/org.mozilla.firefox/.mozilla/firefox`) | `profiles.ini` lists profiles. `places.sqlite` has `moz_places`, `moz_bookmarks` and `moz_historyvisits`. Newer Firefox may move to XDG paths on Linux [unverified]. |

**Mapping into our model:**
- A Chrome/Edge/Brave/Firefox profile or a Safari profile becomes a space.
- Arc spaces map to our spaces 1:1: pinned items become pinned tabs and folders, and favorites become favorites.

**Do not import cookies or passwords from other browsers in v1:**
- Chrome cookies are encrypted (Keychain "Chrome Safe Storage" on macOS, DPAPI plus app-bound encryption on Windows), so importing them is fragile and alarming to users.
- Passwords should come in through the user's own CSV export.

## 6. Settings sync and conflict strategy

Plain per-file last-writer-wins on a shared file is fragile with cloud folders: Dropbox creates "conflicted copy" files and iCloud creates "name 2" files, and concurrent edits to different keys get lost. Recommended instead:

- **One writer per file.** Each device writes only `sync/<device-uuid>.json`. Every device reads all the files in the folder and merges them, so providers never see concurrent writes to the same file.
- **Item granularity.** Each file is a map of `key → {value, ts, device}`. Keys look like `settings.<path>`, `space.<uuid>`, `pin.<uuid>`, `folder.<uuid>`.
- **Merge rule.** For each key the highest `(ts, device_uuid)` wins (a last-writer-wins register). `ts` is a hybrid logical clock: `max(wall_ms, last_seen_ts + 1)`, which limits damage from clock skew.
- **Deletes.** A delete writes a tombstone `{deleted: true, ts}`; tombstones are garbage-collected after 90 days.
- **Ordering.** Pinned-tab order is a fractional index string per item, so concurrent reorders do not clobber each other.
- **Watching.** Use `notify 9.0.1` to watch the sync folder, debounce 2 s, then merge.
- **What not to sync live.** Cookies, site storage, history and open sessions stay backup-only. Live session sync across devices is risky and often rejected by sites.
- **Fallback.** Per-file last-writer-wins by device timestamp is acceptable only for opaque blobs such as a custom CSS file.

## 7. Recommended crate set

| Purpose | Crate and version |
|---|---|
| Encryption | `age 0.13.0` (default-features off) |
| Keychain | `keyring 4.2.0`, or `keyring-core 1.1.0` with the per-OS store crates |
| Archive | `tar 0.4.47`, `zstd 0.14.6` |
| Hashing | `blake3 1.8.9` |
| Atomic writes | `tempfile 3.27.0` |
| Folder watching | `notify 9.0.1` |
| Directories and walking | `dirs 7.0.0`, `walkdir 3.1.1` |
| Import and history | `rusqlite 0.44.0` (bundled, with backup), `plist 1.11.0`, `serde_json 1.0.157` |
| IDs | `uuid 1.30.0` |
| Windows sync-root detection | `windows 0.101.0` |
| Optional remote targets | `opendal 0.60.0` (s3, webdav) behind a feature, or rclone delegation |

## 8. Open items to verify on real machines

- Restoring a WKWebsiteDataStore directory under a new or the same UUID on macOS 14+, and where service worker registrations live.
- The exact WebView2 profile folder (read `ProfilePath`), and whether cookies are lost when a WebView2 data folder is moved across machines.
- WebKitGTK 4.1/6.0 subdirectory names.
- The `~/Library/CloudStorage` naming for each provider, the Google Drive detection method on Windows, and the iCloud for Windows folder name per version.
- Whether NSUbiquitousKeyValueStore works under Developer ID.
- The TCC prompt behavior when accessing iCloud Drive or CloudStorage.

The size probes and the crate-fetch project were local scratch builds and are not part of the repo.

Sources:
- [Apple supported capabilities (macOS)](https://developer.apple.com/help/account/reference/supported-capabilities-macos)
- [Apple Developer ID](https://developer.apple.com/support/developer-id)
- [Apple forum: NSUbiquitousKeyValueStore with Developer ID](https://developer.apple.com/forums/thread/97922)
- [Apple: iCloud Drive on Windows](https://support.apple.com/guide/icloud-windows/icw0144825a5/icloud)
- [Dropbox: locate Dropbox folder (info.json)](https://help.dropbox.com/installs/locate-dropbox-folder)
- [Microsoft Learn: WebView2 user data folder](https://learn.microsoft.com/microsoft-edge/webview2/concepts/user-data-folder)
- [Microsoft Learn: WebView2 multi-profile](https://learn.microsoft.com/lt-lt/Microsoft-Edge/webview2/concepts/multi-profile-support)
- [WebView2Feedback #2023 (EBWebView)](https://github.com/MicrosoftEdge/WebView2Feedback/issues/2023)
- [arc-export (StorableSidebar.json parser)](https://github.com/ivnvxd/arc-export)
- [Arc sidebar export notes](https://supasidebar.com/blog/export-arc-browser-sidebar)