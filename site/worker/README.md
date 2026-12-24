# Update API Worker

The site Worker `orbweave-site` serves the update API of `docs/updates.md` section 4 under `https://orbweave.pulkit.page/api/v1/update/`. Plain ES modules, no npm dependencies.

| Path | Served by |
|---|---|
| `GET /api/v1/update/manifest/{stable,beta,nightly}.json` | `routes.mjs`: the envelope from the `update-manifests` branch, served only once it verifies |
| `GET /api/v1/update/manifest/<other>` | JSON `unknown_channel` |
| `GET /api/v1/update/check?channel=&target=&build=[&version=][&kind=]` | `check.mjs` through `routes.mjs` |
| any other `/api/` path | JSON `not_found` |
| everything else | `env.ASSETS` |

`run_worker_first` is `["/api/*"]`, so every API path, manifests included, runs the Worker and never falls into the site's HTML 404 page.

Manifests are read from `https://raw.githubusercontent.com/pulkitxm/orbweave/update-manifests/manifest/<channel>.json` with `fetch(url, { cf: { cacheTtl: 300, cacheEverything: true } })`, so the Cloudflare edge keeps each one for five minutes. A `404` there is `no_release`; any other status or a network failure is `manifest_unavailable`. Both endpoints open the envelope with the embedded keys and the channel of the path; anything that does not verify is `manifest_invalid` and is never served. A verified envelope is sent byte for byte with `Cache-Control: public, max-age=300, must-revalidate`, `Content-Type: application/json; charset=utf-8`, CORS, `nosniff` and the strong `ETag` `"<sha256 of the bytes>"`; `If-None-Match` with that tag answers `304`. Expiry is left to the browser for the manifest endpoint; the check endpoint refuses an expired one. Verified manifests are memoised per isolate by that hash.

`routes.mjs` exports `createHandler({ keys, now, fetcher })`; `index.mjs`, the Worker entry, exports only the default handler built with `keys.mjs` and the global `fetch`. The handlers live in `routes.mjs` because a Worker entry module may export only handlers. Tests pass their own keys, clock, an in-memory `fetcher` for GitHub, an in-memory `ASSETS` and a fake `UPDATE_LIMITER`.

## Test and run locally

```sh
node --test "site/worker/test/*.test.mjs"
cargo xtask site && npx --yes wrangler@4 dev --config site/wrangler.json
```

`wrangler dev` reads the live manifests from GitHub.

## Signing keys

The owner creates each key offline; nothing here generates or stores one.

```sh
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out 2026a.pem
node site/worker/tools/public-key.mjs 2026a.pem
```

Put the printed 65-byte point under its id in `site/worker/keys.mjs` (hex) and `crates/update/src/keys.rs` (bytes); `config.test.mjs` checks that both list the same keys. Both embed `2026a` and `2027a`; the private keys never leave the owner's machine and the `update-signing` secrets.

GitHub settings for `.github/workflows/update-manifest.yml`, environment `update-signing`, restricted to `main`:

| Name | Kind | Value |
|---|---|---|
| `UPDATE_SIGNING_KEY` | secret | PKCS#8 PEM of the current key |
| `UPDATE_SIGNING_KEY_NEXT` | secret, optional | PEM of the next key while rotating; both sign |
| `UPDATE_SIGNING_KEY_ID`, `UPDATE_SIGNING_KEY_NEXT_ID` | variables, optional | default `2026a`, `2027a` |
| `UPDATE_SIGNER_MACOS`, `UPDATE_SIGNER_WINDOWS` | variables, optional | Team ID and Authenticode CN copied into `signer`; empty leaves it out |

## Publishing

Release assets are named `orbweave-<version>-<target><suffix>`: `.app.zip` (`app_zip`), `.msi`, `.exe`, or no suffix (`bin`). Other assets are ignored.

`update-manifest.yml` modes: `publish` (tag and build from `release.yml`), `resign` (weekly for every channel), `rollout` (`percent`, `0` halts). Each run builds the payload with `make-manifest.mjs`, signs it with `sign-manifest.mjs`, checks it with `verify-manifest.mjs`, and commits `manifest/<channel>.json` to the `update-manifests` branch. That push is the whole release: the Worker reads the branch through GitHub, so publishing needs no Cloudflare credentials and no site deploy. A new manifest reaches clients within about ten minutes (five at the GitHub CDN, five at the Cloudflare edge).
