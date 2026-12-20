# Developing Velo

Rust + Tauri 2, Svelte 5 + GSAP. What Velo does and how to install it is in the [README](../README.md).

Code comments and test names are in German. The German text in the code is also the key for the
English translation (`app/src/lib/en.ts`, `app/src/lib/core.en.ts`, `extension/core.en.js`).

## Layout

| Path | Contents |
|---|---|
| `crates/engine` | Download engine: dynamic segments, resume, rate limiter, binding to a network interface |
| `crates/core` | Queue, storage, VPN kill switch, online check |
| `crates/store` | SQLite |
| `crates/links` | Finds links in text and HTML, follows redirects, groups archive parts |
| `crates/hosters` | Turns file host pages into direct links, based on how the page is built |
| `crates/bridge` | Protocol and named pipe between browser and app, registry entries |
| `crates/nmhost` | Native messaging host (`velo-host.exe`) |
| `crates/testserver` | Local server for the tests |
| `app/` | Interface (SvelteKit) and Tauri shell |
| `extension/` | Browser extension for Chrome, Edge, Opera, Brave and Firefox |

## Develop

```
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cd app && npm install && npm run tauri dev
cd app && npx vitest run && npm run check
cd extension && node ../app/node_modules/vitest/vitest.mjs run
python tools/e2e_extension.py      # extension in a real Firefox, own profile (--edge: Edge)
python tools/e2e_update.py         # does the extension update itself? (--edge: Edge)
```

## Build

```
python tools/build_release.py      # installer (NSIS)
python tools/build_extension.py    # extension and host manifests
python tools/sign_firefox.py       # Firefox signature, needs AMO keys
```

The installer ships the extension, so `dist/firefox/Velo-<version>.xpi` must exist and be signed for the
version in `extension/manifest.json`. Run `sign_firefox.py` first if it is missing.

`build_release.py` creates the installer and a matching `.exe.sig`. It uses the local key
`schluessel/velo-updater.key`. On another machine, set `TAURI_SIGNING_PRIVATE_KEY` to the path of
the private key and, if needed, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Never commit the private key.
The public key is in `app/src-tauri/tauri.conf.json`.

## Updates

Velo looks for a newer stable release at startup and every six hours, or after 15 minutes if the
last check failed. It asks GitHub without signing in. Only a private repository needs GitHub CLI
and an account with read access.

If a network interface (VPN) is selected in the settings, checking and downloading go through it
only. If it is not connected, Velo does not contact anyone.

Before starting the installer, Velo verifies its signature and the version bound to it.

## Publish a release

A push alone does not trigger an update. First raise `version` in `extension/manifest.json` if the
extension changed and sign it, then:

```
python tools/publish_release.py 1.2.3 "What is new"
```

The script sets the version, runs all tests, builds and signs the installer, pushes the tag and
creates the GitHub release with the installer, its signature, both extensions and
`firefox-updates.json`. Firefox reads that file from the latest release (`update_url` in the manifest),
so every release needs it.

## Privacy check

Before anything is uploaded, `tools/privacy_check.py` searches the history, programs and installer
for private data and keys. Turn it on for every push:

```
git config core.hooksPath tools/hooks
```
