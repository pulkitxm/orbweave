# orbweave updates

This is the binding design for automatic updates. It extends `docs/architecture.md`; where the two disagree, `architecture.md` wins and this file is fixed. Background lives in `docs/research/packaging-distribution.md` section 11, which this file replaces for the update mechanism (no minisign, no `self-replace`, no per-install id).

## 1. Goals and non-goals

Goals:

- The browser finds out by itself whether a newer build exists, downloads it in the background, and applies it on "relaunch to update" or at the next start.
- People and agents can check, download and apply at any time through one set of registry commands (UI, CLI, MCP).
- Every update is authenticated by an offline-signed manifest verified with OS crypto, then by size, SHA-256 and the OS code signature.
- Exactly one updater owns each install. Package-managed installs check only and show the package manager command.
- A failed update rolls back by itself. Downgrades and replays are refused.

Non-goals for now:

- Feature flags, remote config, experiments, kill switches for features. The API serves updates only.
- Telemetry, crash reports, install counting, active-user pings. No install id, no cookie, no bucket, no hardware data is sent.
- Delta updates (the engine comes from the OS, the binary is small), background services, scheduled OS tasks, elevated helpers, per-machine Windows installs.
- A "relaunch to pick up the OS engine update" nudge. Possible later; not part of this work.

## 2. Channels and build numbers

| Channel | Source | Cadence |
|---|---|---|
| `stable` | tagged releases `vX.Y.Z` | when released |
| `beta` | tagged prereleases `vX.Y.Z-beta.N` | weekly-ish |
| `nightly` | `main`, prerelease `vX.Y.Z-nightly.YYYYMMDD` | daily when `main` changed |

- `version` is a semver string for display. `build` is a `u64` that orders every build of every channel. The release workflow sets `build = github.run_number` of `release.yml`, so it only grows. Comparisons use `build`; only a running program without a build number (build `0`) is compared by `version`.
- Builds are compiled with `ORBWEAVE_BUILD` (u64) and `ORBWEAVE_CHANNEL` env vars (read with `option_env!`); unset means build `0`, channel `stable`, and an install source of `source` unless `ORBWEAVE_INSTALL_SOURCE` names one (section 7). Package builds from source set it: the flake sets `nix` and the PPA sets `apt`. A `source` build that a package manager installed (`cargo install`, a Nix profile, a deb) is still named after that manager by the path rules.
- Switching channel never downgrades. Moving from nightly build 120 to stable stays on 120 until stable publishes a build above 120.

Targets: `macos-universal`, `windows-x64`, `windows-arm64`, `linux-x64`, `linux-arm64`.

## 3. Signed manifest

### 3.1 Envelope

Each channel has one envelope file, `<channel>.json`, at most 64 KiB:

```json
{
  "payload": "<standard base64, with padding, of the payload bytes>",
  "signatures": [
    { "key_id": "2026a", "sig": "<standard base64 of 64 bytes r||s>" }
  ]
}
```

- Signed message: the ASCII bytes `orbweave-update-v1` followed by one `0x0A`, then the exact payload bytes. The prefix binds the key to this use.
- Algorithm: ECDSA over NIST P-256 with SHA-256. Signature: raw 64-byte `r || s`, big-endian, 32 bytes each (IEEE P1363). Public keys: 65-byte uncompressed X9.63 `04 || X || Y`.
- Verify the signature over the raw bytes before any JSON parsing of the payload. The client accepts the envelope when at least one entry whose `key_id` is embedded in the binary verifies. Unknown key ids are ignored. Zero valid signatures is `bad_signature`.
- Unknown top-level envelope fields are ignored.

### 3.2 Payload (schema 1)

```json
{
  "artifacts": [
    { "kind": "app_zip", "sha256": "<64 lowercase hex>", "signer": "ABCDE12345", "size": 18400123,
      "target": "macos-universal",
      "url": "https://github.com/pulkitxm/orbweave/releases/download/v0.4.2/orbweave-0.4.2-macos-universal.app.zip" }
  ],
  "build": 42,
  "channel": "stable",
  "critical": false,
  "expires_at": "2027-01-07T10:00:00Z",
  "issued_at": "2026-12-24T10:00:00Z",
  "min_os": { "macos": "26.0", "windows": "10.0.22000" },
  "minimum_supported_build": 30,
  "notes_url": "https://orbweave.pulkit.page/changelog/0.4.2/",
  "product": "orbweave",
  "published_at": "2026-12-20T09:00:00Z",
  "rollout_percent": 25,
  "schema": 1,
  "version": "0.4.2"
}
```

| Field | Type | Rule |
|---|---|---|
| `schema` | integer | must be `1`; anything else is `unsupported_schema` |
| `product` | string | must be `orbweave` |
| `channel` | string | `stable`, `beta` or `nightly`; must equal the channel requested |
| `version` | string | semver, at most 64 bytes |
| `build` | integer | `1 ..= 2^53 - 1` |
| `published_at`, `issued_at`, `expires_at` | string | exactly `YYYY-MM-DDTHH:MM:SSZ`, UTC; `issued_at < expires_at` |
| `notes_url` | string | `https://` URL |
| `critical` | bool | security fix: skips rollout and shows the critical pill |
| `rollout_percent` | integer | `0 ..= 100`; `0` halts the release for everyone |
| `minimum_supported_build` | integer | running builds below it are "update required" |
| `min_os` | object | optional keys `macos`, `windows`, `linux`; dotted numeric versions compared numerically per component; a missing key means no minimum |
| `artifacts` | array | one entry per `(target, kind)`, no duplicates |
| `artifacts[].target` | string | one of the five targets |
| `artifacts[].kind` | string | `app_zip`, `msi`, `exe` or `bin` (section 8) |
| `artifacts[].url` | string | exactly `https://github.com/pulkitxm/orbweave/releases/download/<tag>/<file>`: two segments of `A-Z a-z 0-9 . - _ +`, neither starting with `.`, so no `..`, query, fragment, escape or extra path |
| `artifacts[].size` | integer | bytes, `1 ..= 536870912` |
| `artifacts[].sha256` | string | 64 lowercase hex characters |
| `artifacts[].signer` | string or absent | macOS Team ID, or the Windows Authenticode leaf subject common name; absent when the artifact is not OS-signed |

The key id lives in the envelope, not the payload, so one payload can carry several signatures. Clients ignore unknown payload fields, so new optional fields ship without a schema bump. A change that old clients must not misread bumps `schema`.

### 3.3 Canonical serialization

Signatures cover bytes, so verification never re-serializes. Publishing still produces one canonical form so manifests are reproducible and diffable: UTF-8 without BOM, object keys sorted by byte order at every level, no whitespace outside strings, integers only (no floats, no exponent), strings escaped exactly as `JSON.stringify` does, no trailing newline. `verify-manifest.mjs` (section 11.4) fails when `payload != canonical(parse(payload))`.

### 3.4 Keys and rotation

- Embedded keys live in `crates/update/src/keys.rs` as `pub const KEYS: &[(&str, [u8; 65])]` and in `site/worker/keys.mjs`; both list the same ids. Ids are `<year><letter>`: `2026a`, `2027a`.
- Every release embeds the current key and the next key. To rotate: release N embeds `{2026a, 2027a}`; once N is the floor (`minimum_supported_build >= N` or months later), CI signs with both, then only with `2027a`; a later release drops `2026a`. Removing a key from `KEYS` is the revocation path.
- Never change the signing key and the Apple Developer ID or Authenticode identity in the same release.
- Private keys: the current key is the GitHub Actions secret `UPDATE_SIGNING_KEY` (PKCS#8 PEM) in the environment `update-signing`, restricted to `main`. The next key and a sealed backup of the current key stay offline with the owner. The site Worker never holds a private key.
- Test keys are never embedded in release builds. Tests pass their own key set to the verifier.

Known-answer vector (both the Rust and the Worker tests must verify it; generated by Node `crypto.sign` with `dsaEncoding: "ieee-p1363"`):

```text
public  043ab0eed7f1895dffd6d66a6d71cbbe89c2d97a4d2d0142ac52836aac308f006f3fb73fcaa012386419da1262d420b8071323a01ba15a133fd84e7e8609ad6bdf
message 6f726277656176652d7570646174652d76310a7b22736368656d61223a317d   ("orbweave-update-v1\n{\"schema\":1}")
sig     94fac24a0bb79b97fd7271a59e3750bb4575322560457a34a8f5e85a5336948d152e48b81ec47d07846bf3696637334fa683bfe9cb8ecfab29a88e0564c3b46c
```

Flipping any bit of message or signature must fail.

### 3.5 OS verification

`orbweave_sys::sign::verify_p256(public_key: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> Result<bool, SignError>`. `Ok(false)` is a bad signature; `Err` is a malformed key or a missing backend.

| OS | Implementation |
|---|---|
| macOS | `SecKeyCreateWithData` (type `kSecAttrKeyTypeECSECPrimeRandom`, class public) on the 65 bytes; `CC_SHA256` of the message; `SecKeyVerifySignature` with `kSecKeyAlgorithmECDSASignatureDigestRFC4754` on the 64-byte `r||s`. Never the `...RFC4754SHA256` constants: on this macOS they reject standard signatures. |
| Windows | `BCryptImportKeyPair` on the pseudo-handle `BCRYPT_ECDSA_P256_ALG_HANDLE` (0x2E1) with `BCRYPT_ECCPUBLIC_BLOB` = `{ 0x31534345, 32 } || X || Y`; `BCryptVerifySignature(key, NULL, sha256, 32, sig, 64, 0)`; `STATUS_INVALID_SIGNATURE` is `Ok(false)`. |
| Linux | libgcrypt (already dlopened by `crypto/gcrypt.rs`): `gcry_sexp_build` for `(public-key (ecc (curve "NIST P-256") (q %b)))`, `(data (flags raw) (value %b))` with the SHA-256 digest, `(sig-val (ecdsa (r %b) (s %b)))`; `gcry_pk_verify`. Fallback when libgcrypt is absent: `libcrypto.so.3` `d2i_PUBKEY` or `EVP_PKEY_fromdata` plus `EVP_DigestVerify`, with `r||s` re-encoded as a DER `SEQUENCE { INTEGER, INTEGER }` (encoding, not crypto). |

## 4. Update API (Cloudflare)

Base URL: `https://orbweave.pulkit.page/api/v1/update/` (`orbweave_update::BASE_URL`; tests may override it with `ORBWEAVE_UPDATE_BASE`, which never weakens signature checks), served by the existing site Worker `orbweave-site` on its custom domain. No new hostname, certificate, KV, R2 or account change; only `site/wrangler.json` and Worker code change, deployed by the existing `site.yml`. Manifests are not part of that deploy: the Worker reads them from GitHub (section 4.3), so publishing one needs no Cloudflare credentials. The `/api/v1/` prefix leaves room for other APIs later without moving this one.

### 4.1 `GET /api/v1/update/manifest/{channel}.json`

The signed envelope of section 3, byte for byte, read by the Worker from the `update-manifests` branch and served only after it verifies against the embedded keys and names the channel of the path. It is the only endpoint the browser calls.

- Request headers from the browser: `User-Agent: orbweave/<version> (<os>; <arch>; <channel>)`, `Accept: application/json`, `If-None-Match: <stored etag>` when one is stored. `<os>` is `macos`, `windows` or `linux`; `<arch>` is `universal`, `x64` or `arm64`. Nothing else: no cookies, no `Referer`, no query string.
- `200` with the envelope; `304` without a body when `If-None-Match` lists the current ETag (or `*`; `W/` prefixes compare weakly); `404` JSON error `unknown_channel` for other names; `503` JSON `no_release` while nothing is published on the channel, `manifest_invalid` when the envelope does not verify (it is never served), `manifest_unavailable` when GitHub cannot be read.
- An expired but verified envelope is still served: the browser checks `expires_at` itself, and the check endpoint refuses it.
- Response headers, set by the Worker on `200` and `304`: `Content-Type: application/json; charset=utf-8`, `Cache-Control: public, max-age=300, must-revalidate`, `Access-Control-Allow-Origin: *`, `X-Content-Type-Options: nosniff`, and the strong `ETag` `"<lowercase hex SHA-256 of the envelope bytes>"`, which changes exactly when the published bytes change.

### 4.2 `GET /api/v1/update/check`

A computed view for install scripts, agents, CI and `curl`. Runs in the Worker. The browser does not depend on it.

Query parameters:

| Name | Required | Values |
|---|---|---|
| `channel` | yes | `stable`, `beta`, `nightly` |
| `target` | yes | one of the five targets |
| `build` | yes | integer `>= 0`; `0` means "give me the latest" |
| `version` | no | echoed back in `current.version`, never compared |
| `kind` | no | artifact kind; defaults to `app_zip` on macOS, `msi` on Windows, `bin` on Linux |

Unknown parameters are ignored. Request headers are not required; the Worker reads only `CF-Connecting-IP` for rate limiting and never stores it.

Response `200` (always an explicit body, never `204`, so agents and scripts read one shape):

```json
{
  "schema": 1,
  "status": "update_available",
  "channel": "stable",
  "target": "macos-universal",
  "current": { "build": 41, "version": "0.4.1" },
  "latest": {
    "version": "0.4.2", "build": 42, "published_at": "2026-12-20T09:00:00Z",
    "notes_url": "https://orbweave.pulkit.page/changelog/0.4.2/", "critical": false,
    "rollout_percent": 25, "minimum_supported_build": 30, "min_os": "26.0"
  },
  "required": false,
  "artifact": { "kind": "app_zip", "url": "https://github.com/...", "size": 18400123, "sha256": "...", "signer": "ABCDE12345" },
  "envelope": { "payload": "...", "signatures": [] }
}
```

| Field | Type | Meaning |
|---|---|---|
| `status` | string | `update_available` (latest.build > build and an artifact exists), `up_to_date`, `paused` (`rollout_percent == 0`), `unavailable` (no artifact for this target and kind) |
| `current.version` | string or null | echo of `version` |
| `latest.min_os` | string or null | `min_os` entry for the target's OS |
| `required` | bool | `build < minimum_supported_build` and status is `update_available` |
| `artifact` | object or null | set only for `update_available` |
| `envelope` | object | the verbatim envelope, so a caller can verify it |

The check ignores `rollout_percent` other than `0`: like a manual check in the browser, it always offers a released build.

Errors use one shape, `{"error": {"code": "<code>", "message": "<text>", "param": "<name or null>"}}`, with `Content-Type: application/json; charset=utf-8`:

| Status | Code | When |
|---|---|---|
| 400 | `invalid_parameter` | missing or bad `channel`, `target`, `build`, `kind` |
| 404 | `not_found` | any other `/api/` path |
| 404 | `unknown_channel` | manifest path with an unknown channel |
| 405 | `method_not_allowed` | not `GET` or `HEAD`; sends `Allow: GET, HEAD` |
| 429 | `rate_limited` | limiter refused; sends `Retry-After: 60` |
| 503 | `no_release` | no manifest published for the channel yet (GitHub answers `404`); `Retry-After: 3600` |
| 503 | `manifest_invalid` | envelope oversize, not UTF-8 or unparsable, no embedded key verifies, schema unknown, channel mismatch, or (check only) `expires_at` passed; `Retry-After: 300` |
| 503 | `manifest_unavailable` | GitHub answered anything but `200` or `404`, or could not be reached; `Retry-After: 60` |
| 500 | `internal` | anything else |

Headers on every Worker response: `Cache-Control: public, max-age=60` on a check 200 (`public, max-age=300, must-revalidate` on a manifest), `no-store` on errors; `Access-Control-Allow-Origin: *`; `X-Content-Type-Options: nosniff`. `HEAD` returns the same status and headers without a body.

### 4.3 Worker behaviour

- `site/wrangler.json` gains `"main": "worker/index.mjs"`, `assets.binding: "ASSETS"`, `assets.run_worker_first: ["/api/*"]` (every API path runs the Worker, so a channel with nothing published gets JSON, never the site's HTML 404 page), and `"ratelimits": [{ "name": "UPDATE_LIMITER", "namespace_id": "7101", "simple": { "limit": 60, "period": 60 } }]`.
- Routing: `/api/v1/update/manifest/{stable,beta,nightly}.json` goes to the manifest handler, other names under `manifest/` are `unknown_channel`; `/api/v1/update/check` goes to the check handler; any other `/api/` path is a JSON 404; everything else returns `env.ASSETS.fetch(request)` so the site's 404 page keeps working.
- Both handlers read the manifest with `fetch("https://raw.githubusercontent.com/pulkitxm/orbweave/update-manifests/manifest/" + channel + ".json", { cf: { cacheTtl: 300, cacheEverything: true } })`, so the Cloudflare edge keeps each one for five minutes. `404` there is `no_release`; any other status or a network error is `manifest_unavailable`. The envelope is verified with WebCrypto (`crypto.subtle.importKey("raw", 65 bytes, {name: "ECDSA", namedCurve: "P-256"})`, `verify({name: "ECDSA", hash: "SHA-256"}, key, rs64, message)`) against `site/worker/keys.mjs` and checked against the channel. Verified manifests are memoised per isolate keyed by channel and the SHA-256 of the bytes. The manifest handler then sends the bytes; the check handler also checks expiry, then computes the response.
- The source is injectable: `createHandler({ keys, now, fetcher })` in `routes.mjs`; the Worker entry uses the embedded keys and the global `fetch`, tests pass an in-memory fetcher.
- The limiter is applied only to Worker-handled `/api/` requests, manifests included, keyed by `CF-Connecting-IP`. When the binding is absent (local tests), no limit applies.
- No logging of requests, no Analytics Engine, no storage. Nothing about callers is retained by orbweave.

## 5. Client state machine

```text
idle --check--> checking --verified, newer, eligible--> available --download--> downloading --> verifying --> ready --apply--> applying --> (process exits)
               checking --not newer / not eligible--> up_to_date
               checking | downloading | verifying | applying --failure--> error
               error, up_to_date --timer or manual check--> checking
               available --automatic off, managed, metered, unsupported_os, not_writable--> available (with blocked_reason)
```

- `idle`: no check this session yet.
- `checking`: fetching and verifying the manifest. One check at a time; a manual check while a background check runs joins it.
- `up_to_date`: verified manifest offers nothing newer (or the build is not eligible in the rollout, or the release is halted, or the server answers `503` `no_release` because nothing is published on the channel yet; that counts as a successful check, not a failure).
- `available`: a newer eligible build exists. `blocked_reason` says why it is not downloading.
- `downloading`, `verifying`, `ready`, `applying`: section 8.
- `error`: last operation failed. Keeps the last good offer and `ready` staging if any; `retry_at` is set for background retries.

A newer check result replaces an `available` offer. A `ready` build is kept unless the new manifest offers a higher build, which is downloaded into a fresh staging slot and then replaces it.

### 5.1 Decision on a verified manifest

Pure function `policy::decide(&Payload, &Local) -> Decision`, in this order:

1. `channel` differs from the requested channel: reject `channel_mismatch`.
2. `issued_at` older than the stored `issued_at` for this channel: reject `replayed_manifest`.
3. `build` below the stored `highest_build` for this channel: reject `rollback_rejected`.
4. `now > expires_at + 24h`: reject `expired_manifest` (freeze defense).
5. Only after 1 to 4 pass, persist `issued_at`, `highest_build` and the ETag for the channel.
6. `build <= running build` or `build` in `blocked_builds`: `UpToDate`. A running build `0` has no number, so there it is `version <= running version`.
7. No artifact for `(target, layout kind)`: `NoArtifact`.
8. `min_os` for this OS above the running OS version: `UnsupportedOs`.
9. `rollout_percent == 0`: `UpToDate` with `halted: true`.
10. Background check, not `critical`, not required, and `bucket >= rollout_percent`: `UpToDate`.
11. Otherwise `Available { required: running build < minimum_supported_build, critical }`.

`bucket` is a `u8` in `0..100` drawn once with `orbweave_sys::random::random_below(100)` and stored locally. It is never sent anywhere.

### 5.2 Timing

- First background check: `max(launch + 60 s + random(0..60 s), last_success + interval)`.
- `interval` is 5 hours, each wait multiplied by a random factor in `[0.9, 1.1]`. Timers use wall-clock deadlines and are re-evaluated on wake from sleep. A deadline more than 24 hours away means the clock moved back, and the check runs at once; a `last_success` in the future is ignored.
- Failure backoff: `min(15 min * 2^(failures - 1), 5 h)`, same jitter, reset on success. Failed downloads count separately (`download_failures`) and back off the same way.
- `Retry-After` on 429 or 503 other than `no_release`: background checks wait `max(backoff, min(retry_after, 86400 s))`.
- Metered or constrained network, as reported by the OS: background checks and downloads are skipped and retried at the next interval. `orbweave_sys::netcost::metered() -> Option<bool>`: macOS `nw_path_monitor` (`nw_path_is_expensive` or `nw_path_is_constrained`), Windows `INetworkCostManager::GetCost` (not `NLM_CONNECTION_COST_UNRESTRICTED`, or roaming, or over the data limit), Linux `g_network_monitor_get_network_metered`. `None` means unknown and counts as not metered.
- Automatic updates off: no background checks or downloads at all.
- Manual checks (UI, CLI, MCP, menu) run any time: they ignore the schedule, metered state, `Retry-After` (a 429 is reported to the caller) and the rollout bucket. They still obey `rollout_percent == 0`.
- With automatic updates on, an `available` result starts the download at once, unless metered.

### 5.3 Persisted state

`<data_dir>/update/state.json`, written with `orbweave_sys::paths::write_atomic`, guarded by `<data_dir>/update/lock`: an OS lock (`File::try_lock`) on that file. The owner writes its pid to `<data_dir>/update/lock.pid`, a separate file because Windows locks are mandatory and block reading the locked file. The OS drops the lock when the owner exits, so a stale lock never needs cleaning up and two processes can never both take it:

```json
{
  "schema": 1,
  "settings": { "channel": "stable", "automatic": true },
  "bucket": 37,
  "channels": { "stable": { "etag": "\"ab12\"", "issued_at": "2026-12-24T10:00:00Z", "highest_build": 42, "envelope_sha256": "..." } },
  "last_checked_at": "2026-12-24T11:00:00Z",
  "last_success_at": "2026-12-24T11:00:00Z",
  "failures": 0,
  "download_failures": 0,
  "retry_after": null,
  "blocked_builds": [],
  "staged": { "build": 42, "version": "0.4.2", "kind": "app_zip", "path": "...", "ready_since": "2026-12-24T11:02:00Z" }
}
```

The last verified envelope is stored beside it as `<data_dir>/update/<channel>.envelope.json`, so a `304` can be answered from disk and re-verified.

One copy of the browser can serve several data dirs (`--instance`, `ORBWEAVE_DATA_DIR`), so everything about the copy itself lives beside it, not in a data dir. `<name>` is `orbweave`, `orbweave.exe` or `Orbweave.app`:

| File beside the install | Contents |
|---|---|
| `.<name>.lock` | OS lock held while staging, swapping, installing an MSI, counting a launch or rolling back; the others wait up to 10 s |
| `.<name>.transaction.json` | the update that is being proved (section 8.4) |
| `.<name>.history.json` | the last 10 finished updates; a build that failed here is blocked for every data dir |
| `.<name>.starting` | made by the old build before it starts the new one, holds the process id of the new one, removed when a window of the new one shows (section 8.5) |
| `.<name>.quit` | made by the new build when the person quits before it has proved itself |

## 6. Privacy

- The browser sends only the `User-Agent` of section 4.1 (version, os, arch, channel) and an ETag that the server itself produced. The check endpoint receives only what the caller puts in the query.
- No install id, bucket, OS build, locale, hardware, uptime or usage data, ever. The HTTPS session uses an ephemeral configuration: no cookies, no shared URL cache, no credentials.
- Rollout and every decision are computed locally.
- Cloudflare sees the IP address as part of any HTTPS request; the Worker does not record it.
- GitHub never sees clients: the Worker fetches manifests from `raw.githubusercontent.com` itself, and the edge cache answers most requests.

## 7. Install sources

`orbweave_update::source::detect(&Probe) -> Install { source, self_update, command, reason }`. `Probe` wraps the canonical `current_exe()`, env vars and file existence, so tests use a fake. The first match wins:

| Order | Signal | Source | Self-update | Command shown |
|---|---|---|---|---|
| 1 | build-time `ORBWEAVE_INSTALL_SOURCE` other than `direct` and `source` (`snap`, `apt`, `npm`, `pypi`, `nix`, `docker` ...) | that value | no | per source below |
| 2 | `/.dockerenv`, `/run/.containerenv` or env `container` | `docker` | no | `docker pull ghcr.io/pulkitxm/orbweave:latest` |
| 3 | `/.flatpak-info` or env `FLATPAK_ID` | `flatpak` | no | `flatpak update <FLATPAK_ID>` |
| 4 | env `SNAP_NAME` | `snap` | no | `sudo snap refresh orbweave` |
| 5 | path under `/nix/store/` | `nix` | no | `nix profile upgrade orbweave` |
| 6 | path contains `/Cellar/orbweave/`, or `/Caskroom/orbweave/` (the Linux cask) | `brew`, or `brew-cask` for the Linux cask | no | `brew upgrade orbweave` or `brew upgrade --cask orbweave` |
| 7 | `.app` in `/Applications` and `<brew prefix>/Caskroom/orbweave` exists | `brew-cask` | yes (the cask sets `auto_updates true`) | `brew upgrade --cask orbweave` |
| 8 | path under `<MISE_DATA_DIR or ~/.local/share/mise>/installs/orbweave/` | `mise` | no | `mise upgrade orbweave` |
| 9 | path contains `/node_modules/` or `\node_modules\`, or the npm wrapper's cache `<cache>/orbweave/npm/` | `npm` | no | `npm install -g @pulkitxm/orbweave@latest` |
| 10 | `pyvenv.cfg` one level above the exe dir, a `uv/tools` path, or the Python wrapper's cache `<cache>/orbweave/pypi/` | `pypi` | no | `uv tool upgrade orbweave` |
| 11 | exe in `<cargo root>/bin` with `.crates2.json` in the root | `cargo` | no | `cargo install orbweave --locked` |
| 12 | path under `<SCOOP or ~/scoop>/apps/orbweave/` | `scoop` | no | `scoop update orbweave` |
| 13 | `%ChocolateyInstall%\lib\orbweave` exists | `choco` | no | `choco upgrade orbweave -y` |
| 14 | path under `%LOCALAPPDATA%\Microsoft\WinGet\Packages\` | `winget` | no | `winget upgrade --id Pulkitxm.Orbweave` |
| 15 | `/var/lib/dpkg/info/orbweave.list` or `/var/lib/pacman/local/orbweave-bin-*` lists the path | `apt` or `aur` | no | `sudo apt install --only-upgrade orbweave` or `yay -Syu orbweave-bin` |
| 16 | macOS: exe inside `<X>.app/Contents/MacOS/` | `direct`, layout `app_zip` | yes | none |
| 17 | Windows and Linux: receipt `install.json` beside the canonical exe, `{"schema":1,"source":"direct","layout":"msi"\|"exe"\|"bin","channel":"stable"}` | `direct` | yes | none |
| 18 | anything else: `source` for builds without `ORBWEAVE_BUILD` or with `ORBWEAVE_INSTALL_SOURCE=source`, otherwise `unknown` | `source` or `unknown` | no | `git pull && cargo build --release` or `https://orbweave.pulkit.page/download/` |

Receipts are written by the MSI (`msi`), `install.ps1` (`exe`, into `%LOCALAPPDATA%\Programs\Orbweave\`) and `install.sh` (`bin`, into `~/.local/share/orbweave/bin/` with a symlink in `~/.local/bin/`, or `/opt/orbweave/bin/` with a symlink in `/usr/local/bin/` as root). A winget MSI install carries the same receipt and self-updates through the MSI, which keeps winget's record correct. The receipt `channel` is the default channel on first run.

Even with `self_update = yes`, self-update is disabled with a `reason` when: the install directory (macOS: the directory holding the `.app`) is not writable (`not_writable`), the app runs from an App Translocation path (`/AppTranslocation/` in the path, `translocated`), or from a read-only volume such as a mounted dmg (`read_only`). Disabled installs still check and show "Download" with the site link, or the move-to-Applications hint for `translocated`.

Check-only installs follow section 5 for checks; `update.download` and `update.apply` fail with `managed` and the command.

## 8. Download, verify, stage, apply

### 8.1 Artifacts by layout

| Layout | Kind | Artifact | Staging path |
|---|---|---|---|
| macOS `.app` | `app_zip` | `ditto -c -k --keepParent Orbweave.app`, Developer ID signed, notarized, stapled | `<dir of Orbweave.app>/.Orbweave.app.new` |
| Windows MSI | `msi` | per-user MSI, `MajorUpgrade AllowDowngrades="yes"`, Authenticode signed when a cert exists | `<data_dir>\update\staged\<build>.msi` |
| Windows portable | `exe` | the bare `orbweave.exe` | `<install dir>\orbweave.new.exe` |
| Linux | `bin` | the bare ELF executable | `<dir of exe>/.orbweave.new` |

### 8.2 Download

- `orbweave_sys::https` only. URLs must be `https://`; redirects must stay `https://`, at most 10. The initial URL must pass the prefix rule of section 3.2.
- Download to `<data_dir>/update/download/<build>.<kind>.part`. Resume with `Range: bytes=N-`; accept only `206` with a matching `Content-Range`, otherwise restart from zero. A resumed file that fails verification is deleted and downloaded once more from zero, since the first part may be the damaged one. Partial files of other builds are deleted.
- A full disk is `disk_full`, and the partial file is deleted to give the space back. The same holds for staging and for the swap: every copy is written beside its place and renamed only when it is whole, so running out of space at any byte leaves the installed build, and a rollback needs no free space.
- Abort when more than `size` bytes arrive. Progress events every 256 KiB or 250 ms.

### 8.3 Verify (state `verifying`), in this order

1. File length equals `size`, else `size_mismatch`; delete.
2. Streaming SHA-256 (`orbweave_sys::hash::Sha256`) equals `sha256`, else `hash_mismatch`; delete.
3. Hash the download again right before it leaves the download folder (size and SHA-256 as in 1 and 2), then move it to the staging path (same volume as the install; copy then rename when the download dir is on another volume). macOS: `/usr/bin/ditto -x -k <zip> <staging>`. A failed check here leaves an older `ready` staging slot untouched.
4. OS code signature, same-signer rule: the new code must be signed by the same identity as the running code, and must equal `signer` when the manifest names one.
   - macOS: `SecStaticCodeCreateWithPath` on the staged bundle, `SecStaticCodeCheckValidityWithErrors` with `kSecCSCheckAllArchitectures | kSecCSCheckNestedCode | kSecCSStrictValidate | kSecCSRestrictSymlinks` against the running app's own designated requirement (`SecCodeCopySelf` plus `SecCodeCopyDesignatedRequirement`), then the Team ID from `SecCodeCopySigningInformation` equals `signer`. This also keeps TCC grants. Then remove `com.apple.quarantine` recursively with `removexattr(..., XATTR_NOFOLLOW)`.
   - Windows: `WinVerifyTrust` with `WINTRUST_ACTION_GENERIC_VERIFY_V2`, `WTD_UI_NONE`, `WTD_REVOKE_WHOLECHAIN`, `WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT`, then the leaf subject CN (`WTHelperProvDataFromStateData`, `WTHelperGetProvSignerFromChain`, `CertGetNameStringW`) equals both the running exe's signer and `signer`. A running exe without a signature accepts only an artifact without `signer`.
   - Linux: no OS code signature; the signed manifest plus SHA-256 is the chain.
   - On macOS and Windows, when the running code's own signature cannot be read (an OS error, as opposed to "unsigned"), the check fails closed with `code_signature`; it never falls back to treating the running code as unsigned.
5. Run the staged build twice, 20 s limit each: with `--version`, and with `--update-try <launch words>`, which it answers with success. The second run shows that the build still accepts the words this browser was started with, so every later build has to keep `--update-try`, and also `--update-watched`, which the old build uses to start it (section 8.5). A build that cannot be run or exits with an error is `wont_start`: it is removed and added to `blocked_builds`, and the running copy is never touched. An MSI cannot be tried here; the helper does it after the install.
6. Write `staged` to `state.json`, including the artifact `sha256` and `signer`. State becomes `ready`, `ready_since = now`. If the staging slot of an older `ready` build was cleared by a failed attempt, that `ready` build is dropped.

Any failure here is an `error` with the matching code; staging is removed; the next background check retries. A `ready` build that is still on disk stays `ready`.

### 8.4 Apply (state `applying`)

Preconditions: state `ready`; no agent task running other than the caller's (else `busy`, unless `force`); sessions flushed through the normal quit path.

Everything below runs under the lock beside the install. If another browser already put this build on disk, only the relaunch is left to do.

0. Re-verify the staged build, because it may have sat on disk for days: `app_zip` repeats the step 4 code signature check on the staged bundle; `exe`, `msi` and `bin` hash the staged file against the stored `sha256`. Failure is `code_signature` or `hash_mismatch`, removes the staging slot and clears `staged`; nothing is swapped and the previous copy is kept. Then the two runs of section 8.3 are repeated, because the computer may have changed since.
1. Write `.<name>.transaction.json` and flush it: `{from_build, from_version, to_build, to_version, layout, installed_path, staging_path, previous_path, started_at, launches: 0, healthy: false, asked: false}`.
2. Swap, per layout:
   - `app_zip`: every file of the bundle was flushed when it was staged; `renamex_np(staging, installed, RENAME_SWAP)`, then rename the staging path (now the old bundle) to `<dir>/.Orbweave.app.previous`. The running process keeps its mapped files. If the process dies between the two, the next start finishes the rename.
   - `exe`: `MoveFileExW(installed, <dir>\orbweave.previous.exe, 0)`, then `MoveFileExW(staging, installed, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`. Never `MOVEFILE_DELAY_UNTIL_REBOOT`. Each move is retried for 2 s while another program (a virus scanner) holds the file, and if the second move fails the first is undone. Windows cannot replace a running exe in one step, so a power cut exactly between the two moves leaves no `orbweave.exe`; `orbweave.previous.exe` beside it is the complete old build.
   - `bin`: `link(installed, <dir>/.orbweave.previous)`, `fsync`, `chmod 0755` on staging, `rename(staging, installed)`, `fsync` the directory.
   - `msi`: copy the installed exe to `<install dir>\orbweave.previous.exe` and to `<data_dir>\update\helper\orbweave.exe`, then spawn the helper detached as `orbweave update finish --wait-pid <pid> --msi <staged.msi> --sha256 <hex> --installed <exe> -- <launch words>`. This is an internal call, not a command. The helper takes the lock, waits up to 120 s for the pid to exit, checks the hash again, runs `%SystemRoot%\System32\msiexec.exe /i <msi> /qn /norestart` by full path (never a search-path lookup) and then:
     - `0` or `3010`: installed. The new exe is run as in section 8.3, step 5; if that fails the previous exe is put back and the build is blocked.
     - `1618` (another install is running), a changed file, or no exit code: nothing is blocked, a later check tries again.
     - any other code: the build is blocked.
     - In every case, if the installed exe is gone the previous exe is put back, and the browser is started again, also when the helper itself fails. Opening the browser during the install prints a line and exits; the helper opens it when it is done.
3. Start the previous copy as the watcher of section 8.5, detached. For an MSI the helper is the watcher. It gets the launch words of the running browser, without addresses, so the session restore brings back windows and tabs.
4. Exit. The watcher waits up to 120 s for this process to end and then starts the new build.

At the next start: a quit never installs anything. When a build is `ready` and automatic updates are on, or it was asked for with `--no-relaunch`, the old build performs steps 0 to 4 early in `main`, before a window opens, and the new build opens with all the words of this launch, addresses included. So there is always an old build that watches the new one. If the update cannot be installed, the old build prints the reason and opens as usual. The launching process stays until the browser can be reached, so a command that started it finds it. With `--headless` it stays as long as the browser, for a service manager that watches it. An MSI installs this way only when a person opens the browser: a program that waits for an agent's or a headless launch would hold the exe that the MSI has to replace.

A `required` update (running build below `minimum_supported_build`) is not forced: it skips the rollout bucket and turns the pill red, and is applied by the pill or at the next start like any other.

### 8.5 Health and rollback

The old build watches the first start of the new one, so a new build that does not work is replaced without anybody doing anything, even when it crashes in its first line.

- **The watcher** is the previous copy, run as `--update-watch <installed> <pid> <attached|detached> <launch words>`. It is a plain process of the person, not a service, and it ends as soon as the new build is healthy, the person quits, or it has put the old build back. It counts the launch in the transaction, makes `.<name>.starting`, starts the new build with `--update-watched <launch words>`, and looks every 100 ms. On macOS the new build is started with `/usr/bin/open -n -W` (LaunchServices, so the app stays its own TCC-responsible process), on Windows and Linux directly.

  | What the watcher sees | What it does |
  |---|---|
  | the transaction is gone | the new build is healthy, done |
  | the process ended and `.<name>.quit` is there | the person quit, done; the next start proves the build again |
  | the process ended otherwise, first time | starts it once more, without the addresses if a window had shown |
  | the process ended otherwise, second time | rolls back and opens the old build |
  | 60 s and no window (`.<name>.starting` is still there) | stops it, rolls back and opens the old build |

  A launch without a window (`--hidden`, `--agents-only`, `--headless`) counts as shown when the browser runs. If `.<name>.starting` cannot be written, for example on a full disk, there is no time limit.
- **At start.** Early in `main`, before platform init, the binary reads the transaction and compares its own build number:
  - It is `to_build` and was started by the watcher: write its process id to `.<name>.starting` and go on.
  - It is `to_build` and somebody else started it: hand the launch to the watcher and wait as in section 8.4. At the third launch that never became healthy, the watcher rolls back at once.
  - It is `from_build` and `launches` is 0: the swap never happened (the process was killed before it). Drop the transaction; the staged build stays `ready`.
  - It is `from_build` and `launches` is above 0: a rollback moved the files and was killed before it was written down. Block `to_build`.
- A launch counts only when it can prove something: not for headed launches without a display, a browser tied to another process (`ORBWEAVE_WATCH_PID`), or a second launch that only hands its address to the running browser.
- **Healthy** means 30 s passed and a window's chrome sent `ready`, or the person quit after that `ready`. Then the transaction moves to the history. A build whose window never gets ready does not become healthy.
- **Rolling back**, in this order, so that being killed at any point is repaired by the next start: write the transaction with `launches` of at least 1; reverse the swap (`app_zip`: `renamex_np` swap with `.Orbweave.app.previous`; `exe` and `msi`: rename the installed exe to `orbweave.failed.exe`, since Windows lets a running image be renamed but never replaced, then rename the previous one back; `bin`: rename previous over installed); record the failure in the history, which blocks `to_build` in every data dir; relaunch with `--update-rolled-back`. The restored build shows its windows and tabs, a toast, and an `error` with code `rolled_back`.
- An update replaces only the program. On Linux the menu entry, icons, manual page and shell completions stay those of the last run of the install script. That is safe: the menu entry starts the program by its path with arguments every build keeps (`%U` and `--new-window`), and the completions ask the installed program (`orbweave __complete`), so they always know its commands. Only the manual page can lag behind; `orbweave help` never does, and running the install script again refreshes all of them. Later builds have to keep `__complete`, `--new-window` and the icon name.
- After an MSI rollback Windows still lists the newer version as installed until the next update.
- `update.rollback` does the same on request while the previous copy exists, and the message says it was asked for (`asked`). Previous copies are deleted at the start of the next apply.
- Downgrade protection: the client never stages a build at or below the running build, except through rollback. Rollback never removes entries from `blocked_builds`; a higher build fixes things.

## 9. UX

- Sidebar pill at the bottom of the sidebar, drawn by the chrome from `state.update`:
  - `ready`: "Update ready, relaunch". Neutral for 2 days after `ready_since`, amber from 2 days, red from 7 days. Click runs `update.apply`.
  - `critical` or `required`: red at once, "Critical update, relaunch" or "Update required, relaunch".
  - `available` with a managed source: "Update available"; click opens the settings section.
  - Hidden in every other state. No OS notifications, no modal dialogs.
- Settings, section "Updates": current version and build, channel select (Stable, Beta, Nightly; choosing Nightly shows a one-line warning), "Automatic updates" toggle, "Last checked" relative time (absolute on hover), "Check now" button with inline progress and result, "Relaunch to update" button when `ready`, release notes link, error line with the message in plain words, and for managed or disabled installs the command with a copy button or the download link.
- Command bar entries and the macOS app menu item "Check for Updates..." run `update.check` and open the settings section.
- After rollback: a toast with the sentence of the `rolled_back` error, such as "Version 0.4.2 did not work on this computer, so orbweave went back to 0.4.1. It will not install 0.4.2 again."
- Outdated nag: with automatic updates off and the build older than 56 days (`ORBWEAVE_BUILD_TIME`), the pill shows "Orbweave is out of date" and opens settings.

## 10. Commands (agent parity)

All are registry commands with CLI, MCP and UI surfaces, `when_to_use` lines and examples; `parity::check` must pass.

| Id | CLI | MCP tool | Permission | Params | Output |
|---|---|---|---|---|---|
| `update.status` | `orbweave update status` | `update_status` | Read | none | Status |
| `update.check` | `orbweave update check` | `update_check` | Read | none (always manual) | Status after the check |
| `update.download` | `orbweave update download` | `update_download` | Manage | `wait: bool = false` | Status (`downloading`, or `ready` when `wait`) |
| `update.apply` | `orbweave update apply [--force] [--no-relaunch]` | `update_apply` | Admin | `force: bool = false`, `relaunch: bool = true` | `{ "applying": true, "to_version": "...", "relaunched": true }` |
| `update.rollback` | `orbweave update rollback` | `update_rollback` | Admin | none | `{ "rolling_back": true, "to_version": "..." }` |
| `update.settings.get` | `orbweave update settings get` | `update_settings_get` | Manage | none | `{ "channel": "stable", "automatic": true }` |
| `update.settings.set` | `orbweave update settings set [--channel <c>] [--automatic \| --no-automatic]` | `update_settings_set` | Manage | `channel?: enum`, `automatic?: bool` | the new settings |

Status shape:

```json
{
  "state": "ready",
  "current": { "version": "0.4.1", "build": 41, "target": "macos-universal" },
  "channel": "stable",
  "automatic": true,
  "install": { "source": "direct", "self_update": true, "command": null, "reason": null },
  "last_checked_at": "2026-12-24T11:00:00Z",
  "next_check_at": "2026-12-24T16:03:00Z",
  "available": { "version": "0.4.2", "build": 42, "published_at": "2026-12-20T09:00:00Z", "notes_url": "https://...", "critical": false, "required": false, "size": 18400123 },
  "progress": null,
  "ready_since": "2026-12-24T11:02:00Z",
  "blocked_reason": null,
  "error": null,
  "outdated": false
}
```

`state` is one of the section 5 states. `blocked_reason` is null or `automatic_off`, `metered`, `managed`, `unsupported_os`, `not_writable`, `translocated`, `read_only`, `busy`. `error` is null or `{code, message, detail, retry_at}`; `message` is a sentence for a person, `detail` the technical reason. Codes: `network`, `http_status`, `rate_limited`, `bad_signature`, `unsupported_schema`, `malformed_manifest`, `channel_mismatch`, `replayed_manifest`, `rollback_rejected`, `expired_manifest`, `no_artifact`, `size_mismatch`, `hash_mismatch`, `code_signature`, `managed`, `busy`, `apply_failed`, `rolled_back`, `disk_full`, `wont_start`.

- Every status change emits `update.changed` (payload: Status) on the event stream and refreshes `state.update` in the chrome state.
- Setting `channel` triggers a background-style check at once. Setting `automatic` to true schedules the normal first check.
- When no browser is running, `update` commands start one like every other command; with `--no-launch` they say that orbweave is not running.

## 11. Code layout

### 11.1 `crates/update` (`orbweave-update`)

Depends on `orbweave-sys`, `orbweave-registry`, `serde`, `serde_json`. No platform or UI dependency, so the CLI can use it headless.

| Module | Contents |
|---|---|
| `keys.rs` | embedded `KEYS` |
| `manifest.rs` | `Envelope`, `Payload`, `Artifact`, `Target`, `Kind`, `Channel`; `verify(bytes, keys) -> Result<Payload, VerifyError>`; field validation of section 3.2 |
| `time.rs` | the fixed RFC 3339 format: parse and format |
| `policy.rs` | `decide` of section 5.1 |
| `schedule.rs` | next-check deadline from settings, last success, failures, retry-after, and an injected random source |
| `state.rs` | `State` enum, transitions, persisted `state.json`, lock file |
| `source.rs` | `Probe` trait and `detect` of section 7 |
| `download.rs` | resumable download and verification steps 1 and 2 |
| `apply/mod.rs`, `apply/macos.rs`, `apply/windows.rs`, `apply/linux.rs` | staging, code signature step, swap, relaunch, `Ledger` (the files beside the install), `early_guard`, rollback |
| `apply/watch.rs` | the watcher of section 8.5: `judge` and `goes_back` decide, `watch` runs them against the `Browser` trait, `Program` is the real browser |
| `apply/bundle.rs` | the bundle swap, its repair and its flush; plain functions that also run in the Linux tests |
| `disk.rs` | the writes of the updater; in debug builds `leave_room` makes them fail after a number of bytes, for the tests of a full disk |
| `apply/preflight.rs` | the two runs of a staged build before it is trusted |
| `service.rs` | `Updater`: one worker thread, a command channel, the timer; `trait Host { fn agents_busy(&self, caller: Option<&str>) -> bool; fn emit(&self, status: &Status); }` |
| `commands.rs` | the `CommandSpec` list of section 10 and handlers `fn handle(&Updater, id, args) -> Result<Value, String>`; the `orbweave` crate registers them |

### 11.2 Additions to `crates/sys`

Same style as today: raw `#[link]` blocks and Linux `dlopen` through `dylib.rs`. Target-specific OS binding crates from `policy/allowed-crates.txt` are allowed where raw FFI is impractical: `objc2`, `objc2-foundation` (features `NSURLSession`, `NSURLRequest`, `NSURLResponse`, `NSURL`, `NSError`, `NSData`, `NSString`, `NSDictionary`, `block2`) and `block2` on macOS; `windows` (features `Networking_Connectivity`, `Foundation`) on Windows.

| Module | API | Backends |
|---|---|---|
| `https` | `get(&Request, max_body) -> Result<Response, HttpsError>`; `download(&Request, dest, &mut progress, &AtomicBool cancel) -> Result<Downloaded, HttpsError>`; `Request { url, headers, timeout, if_none_match, range_from, if_range }`; `Response { status, headers, body, final_url }` | macOS `NSURLSession` with `ephemeralSessionConfiguration`, completion handlers bridged to a std channel, redirect delegate refusing non-https; Windows WinHTTP sync mode, `WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY`, TLS 1.2 and 1.3, HTTP/2, default redirect policy; Linux `libsoup-3.0.so.0` dlopened, `soup_session_send` plus `g_input_stream_read`, content decoder disabled for downloads, a `GCancellable` for the deadline |
| `sign` | `verify_p256` of section 3.5 | `apple.rs`, `cng.rs`, `gcrypt.rs`, `openssl.rs` |
| `hash` | `Sha256` streaming hasher (`new`, `update`, `finish`) beside the existing `sha256` | `CC_SHA256_Init/Update/Final`, `BCryptCreateHash/HashData/FinishHash`, GLib `g_checksum_new/update/get_digest` |
| `codesign` | `verify_same_signer(path, expected: Option<&str>) -> Result<Signer, CodeSignError>`; `own_signer() -> Option<Signer>` | macOS SecStaticCode and SecCode; Windows WinTrust and Crypt32; Linux returns `Unsupported` |
| `netcost` | `metered() -> Option<bool>` | section 5.2 |
| `fsx` | `swap(a, b)` (`renamex_np` `RENAME_SWAP`), `replace(src, dst)`, `strip_quarantine(path)`, `is_read_only(path)` | per OS |

`orbweave-net` stays loopback-only and gets no TLS.

### 11.3 Tests (client)

- `sys`: the section 3.4 vector verifies and every single-bit flip fails, on all three OSes in CI; malformed keys error; `Sha256` streaming equals one-shot. `orbweave-net` has no TLS, so `https` cannot be tested against a loopback server; it gets CI-only tests against `https://orbweave.pulkit.page/`, gated by `ORBWEAVE_NET_TESTS=1`, for 200, 304 with `If-None-Match`, a resumed range download, and refusing an `http://` URL.
- `update`: fixtures in `crates/update/tests/vectors/` (envelopes signed by a test key whose public key is committed, private key discarded; a Node script `make.mjs` beside them regenerates them). Cases: valid, tampered payload, unknown key only, one bad and one good signature, bad base64, oversize, non-canonical but validly signed (accepted by the client), every field rule. `policy` table tests for each step of 5.1, including that a rejected manifest never updates stored values. `schedule` bounds for jitter, backoff and Retry-After caps. `state` transitions. `source` with a fake `Probe` for each row of section 7. Apply swaps on temp directories (Linux and Windows CI; macOS with an ad-hoc signed temp bundle). Early-guard and watcher decisions as pure functions of the transaction. `tests/interrupted.rs` stops every layout's swap and rollback at each step and starts the browser again; `tests/download.rs` cuts, damages and fills up downloads; `crates/orbweave/tests/e2e_update.rs` lets a real old build install new ones that exit with an error, are killed, hang without a window, crash after their window, or start well (Linux, in a real window). `parity::check` over `commands.rs`.

### 11.4 Cloudflare side (under `site/`)

```text
site/wrangler.json            main, assets.binding, run_worker_first, ratelimits (section 4.3)
site/worker/index.mjs         Worker entry, exports only the default handler
site/worker/routes.mjs        routing, manifest source and memo, manifest and check handlers
site/worker/check.mjs         query validation and the response of 4.2
site/worker/envelope.mjs      decode, WebCrypto verify, payload validation, expiry
site/worker/http.mjs          json(), error(), common headers, manifest response and If-None-Match, HEAD handling
site/worker/keys.mjs          embedded public keys, same ids as crates/update/src/keys.rs
site/worker/tools/canonical.mjs
site/worker/tools/make-manifest.mjs    payload from release assets: size and sha256 computed locally
site/worker/tools/sign-manifest.mjs    crypto.sign("sha256", prefix + payload, {key, dsaEncoding: "ieee-p1363"})
site/worker/tools/verify-manifest.mjs  envelope checks, canonical form, signatures, expiry, URLs
site/worker/tools/local-service.mjs    the whole update service on 127.0.0.1 over HTTPS, with faults (section 11.5)
site/worker/test/*.test.mjs   node --test
```

Publishing:

- Manifests live on the branch `update-manifests` as `manifest/stable.json`, `manifest/beta.json`, `manifest/nightly.json`. Its history is the public log of every manifest ever served.
- `.github/workflows/update-manifest.yml` (`workflow_dispatch` with `channel`, `mode` = `publish`, `resign` or `rollout`, `percent`; plus a weekly `schedule` running `resign` for every channel) runs in environment `update-signing`: builds or edits the payload, sets `issued_at = now` and `expires_at = now + 14 days`, signs, runs `verify-manifest.mjs`, commits and pushes to `update-manifests`. That push is the whole publish: no site deploy, no Cloudflare credentials. The release workflow calls `publish` after the release is out, because the job downloads the published files to hash them.
- The Worker reads the branch through `raw.githubusercontent.com` (section 4.3). `site.yml` deploys only the site and the Worker code and never handles manifests, so a site deploy can neither drop nor roll back a manifest.
- Halting a release: `mode=rollout percent=0`. A bad build is replaced by shipping a fixed build with a higher `build`; clients never move back to an older build through the manifest (only through section 8.5).
- Caching: up to 5 minutes at the GitHub CDN, 5 at the Cloudflare edge (`cf.cacheTtl`) and `max-age=300` at clients, so a halt reaches every client within about 15 minutes of the push. The check endpoint `max-age=60`. The Cache API is not used.

Worker tests (`node --test site/worker/test/`, light): routing (non-`/api` falls through to `ASSETS`, unknown `/api` is a JSON 404); the manifest endpoint through an in-memory GitHub fetcher (byte-for-byte body, headers, strong ETag, `If-None-Match` to `304`, the exact source URL and `cf` options, `no_release` on `404`, `manifest_unavailable` on other failures, never serving an envelope that does not verify); the embedded keys match `keys.rs`; every 400 case; each `status` value; `required`; `HEAD`; 405 with `Allow`; 429 with `Retry-After` from a fake limiter; 503 for missing, unparsable, unsigned, unknown-key and expired manifests; headers on every response; the section 3.4 vector through WebCrypto; canonical serializer; make, sign, verify round trip with a key generated at test time. CI also runs `npx wrangler@4 deploy --dry-run --outdir <tmp> --config site/wrangler.json`. Nothing is deployed from a branch.

### 11.5 Trying the whole path locally

`local-service.mjs` serves the real Worker handler and release assets from a folder, with a certificate you make:

```text
node site/worker/tools/local-service.mjs --dir <dir> --cert <pem> --cert-key <pem> --public-key <id>=<hex> [--port 8443]
<dir>/manifest/stable.json          an envelope from make-manifest.mjs and sign-manifest.mjs
<dir>/download/v0.4.2/<asset>       the files the manifest names
<dir>/fault.json                    read on every request; {} or no file means no fault
```

Faults: `raw` (answer the manifest request with this file of `<dir>`), `corrupt` (flip the byte at this offset), `size` (send this many bytes), `cut` (drop the connection after this many bytes), `redirect` (send this `Location`), `status` (answer with this status).

`ORBWEAVE_UPDATE_BASE` points a browser at it, but the browser still trusts only the keys in `keys.rs` and only `https`. A full run therefore needs a throwaway build with a test key in `keys.rs`, the asset host name pointed at 127.0.0.1 and the test certificate trusted, all in a sandbox. Never commit such a key.
