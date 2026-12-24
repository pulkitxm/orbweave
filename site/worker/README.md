# Update API Worker

The site Worker `orbweave-site` serves the update API of `docs/updates.md` section 4 under `https://orbweave.pulkit.page/api/v1/update/`. Plain ES modules, no npm dependencies.

| Path | Served by |
|---|---|
| `GET /api/v1/update/manifest/{stable,beta,nightly}.json` | static assets, excluded by name from `run_worker_first`; `Cache-Control` and CORS from the `_headers` that `cargo xtask site` writes |
| `GET /api/v1/update/manifest/<other>` | JSON `unknown_channel` |
| `GET /api/v1/update/check?channel=&target=&build=[&version=][&kind=]` | `check.mjs` through `routes.mjs` |
| any other `/api/` path | JSON `not_found` |
| everything else | `env.ASSETS` |

`routes.mjs` exports `createHandler({ keys, now })`; `index.mjs`, the Worker entry, exports only the default handler built with `keys.mjs`. Tests pass their own keys, clock, an in-memory `ASSETS` and a fake `UPDATE_LIMITER`.

Two differences from `docs/updates.md`, both found by running `wrangler dev`: `run_worker_first` excludes the three manifest names instead of `manifest/*`, because with `not_found_handling: 404-page` a missing asset never reaches the Worker; and `_headers` sets no `Content-Type` for manifests, so the assets layer sends `application/json` for a manifest and `text/html` for the 404 page of a channel with nothing published yet. The Worker handlers live in `routes.mjs` because a Worker entry module may export only handlers.

## Test and run locally

```sh
node --test "site/worker/test/*.test.mjs"
cargo xtask site && npx --yes wrangler@4 dev --config site/wrangler.json
```

## Signing keys

The owner creates each key offline; nothing here generates or stores one.

```sh
openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out 2026a.pem
node site/worker/tools/public-key.mjs 2026a.pem
```

Put the printed 65-byte point under its id in `site/worker/keys.mjs` and `crates/update/src/keys.rs`. Until `keys.mjs` lists a key, the check endpoint answers `manifest_invalid` and `verify-manifest.mjs` fails.

GitHub settings for `.github/workflows/update-manifest.yml`, environment `update-signing`, restricted to `main`:

| Name | Kind | Value |
|---|---|---|
| `UPDATE_SIGNING_KEY` | secret | PKCS#8 PEM of the current key |
| `UPDATE_SIGNING_KEY_NEXT` | secret, optional | PEM of the next key while rotating; both sign |
| `UPDATE_SIGNING_KEY_ID`, `UPDATE_SIGNING_KEY_NEXT_ID` | variables, optional | default `2026a`, `2027a` |
| `UPDATE_SIGNER_MACOS`, `UPDATE_SIGNER_WINDOWS` | variables, optional | Team ID and Authenticode CN copied into `signer`; empty leaves it out |

## Publishing

Release assets are named `orbweave-<version>-<target><suffix>`: `.app.zip` (`app_zip`), `.msi`, `.exe`, or no suffix (`bin`). Other assets are ignored.

`update-manifest.yml` modes: `publish` (tag and build from `release.yml`), `resign` (weekly for every channel), `rollout` (`percent`, `0` halts). Each run builds the payload with `make-manifest.mjs`, signs it with `sign-manifest.mjs`, checks it with `verify-manifest.mjs`, commits `manifest/<channel>.json` to the `update-manifests` branch and runs `site.yml`, which copies the manifests into `dist/site/api/v1/update/manifest/`.
