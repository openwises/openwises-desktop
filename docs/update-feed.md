# Desktop update feed

Any desktop build (this Electron app from 0.1.1, or a later rebuilt client) reads one
signed feed and installs whatever installer it names. 0.1.0 had no updater, so 0.1.0 → 0.1.1
is a one-time manual install; from 0.1.1 on updates are automatic.

## Where
- Feed: `https://openwises.com/downloads/desktop/latest.json`
- Files: `https://openwises.com/downloads/desktop/<version>/…` (server: `/www/wwwroot/openwises.com/downloads/desktop/`,
  nginx alias, outside the homepage releases). Old version folders stay.
- `latest.json` is replaced last, atomically (`mv`), after every file it names is uploaded and sha-checked.

## Key
- ed25519. Private key: `/opt/openwises-work/.desktop-update-key` on xt (PEM, root, 0600). Never committed, never copied elsewhere.
- Public key (built into the app: `tauri/crates/ow-core/src/update.rs`, and in minisign form in `tauri/app/tauri.conf.json`):
  ```
  -----BEGIN PUBLIC KEY-----
  MCowBQYDK2VwAyEAkgB60pPACI4HiCU5/Y14cTE489+dMLAucZH6VyqKZUk=
  -----END PUBLIC KEY-----
  ```
  Raw 32-byte key (base64, for libraries that want raw keys such as minisign/Tauri-style verifiers):
  the last 32 bytes of the DER above, `kgB60pPACI4HiCU5/Y14cTE489+dMLAucZH6VyqKZUk=`.
- A new client must embed this same key to stay on the same feed. Rotating it needs one release
  signed by the old key that ships the new key.

## Envelope (`latest.json`)
```json
{"alg":"ed25519","signed":"<manifest JSON as a string>","signature":"<base64 ed25519 signature of the UTF-8 bytes of signed>"}
```
The signature covers the exact `signed` string, so whitespace inside it does not matter. The
app refuses: missing/other `alg`, a signature that does not verify, a manifest it cannot parse.

## Manifest (the `signed` string)
```json
{"schema":1,"product":"openwises-desktop","version":"0.1.1","released":"2026-11-11T13:00:00.000Z",
 "assets":{
  "mac-arm64":{"kind":"app-zip","url":"0.1.1/OpenWises-Desktop-0.1.1-mac-arm64.zip","fallback":"0.1.1/OpenWises-Desktop-0.1.1-mac-arm64.dmg","size":1,"sha256":"<hex>","sha512":"<base64>"},
  "mac-x64":{"kind":"app-zip", …},
  "win-x64":{"kind":"nsis","url":"0.1.1/OpenWises-Desktop-0.1.1-win-x64.exe","args":["/S","--force-run"], …},
  "linux-x64-appimage":{"kind":"appimage","url":"0.1.1/OpenWises-Desktop-0.1.1-linux-x86_64.AppImage", …},
  "linux-x64-deb":{"kind":"deb","url":"0.1.1/OpenWises-Desktop-0.1.1-linux-amd64.deb", …}}}
```
Rules the app enforces:
- `schema` 1, `product` `openwises-desktop`, `version` `X.Y.Z`; only a strictly newer version is offered (no downgrade).
- Asset keys: `mac-arm64`, `mac-x64`, `win-x64`, `win-arm64`, `linux-x64-appimage`, `linux-x64-deb`, `linux-arm64-*`.
  A missing key means "no update for this computer".
- `url` / `fallback` are relative to the feed folder (or absolute) and must be on the feed's own origin.
- `size`, `sha256` (hex) and `sha512` (base64) are required except for `deb`; the download must match all three.
- `kind` must fit the computer:
  - `app-zip` (macOS): a zip holding exactly one `.app` at its top. The app unzips it with `ditto`, clears
    `com.apple.quarantine`, swaps the whole bundle in place (old one kept until the app exits, then removed), opens the new one.
    The new bundle may have a different executable name. If the app folder is not writable (or the app runs translocated
    or from the dmg), the app opens `fallback` (the .dmg) in the browser instead.
  - `nsis` (Windows): the installer runs detached with `args` (default `["/S","--force-run"]`; at most 4 flags of the form
    `/X` or `-x`/`--xx`), then the app quits. `msi`: `msiexec /i <file> /qn /norestart`, then the app quits.
  - `appimage`: the file named by `$APPIMAGE` is replaced (same folder, atomic rename, mode 755), started, and the app quits.
  - `deb`: the app only shows 「有新版本」 with a download button (opens `url`); it never replaces itself.

## App behaviour
Checks 15 s after start and every 6 h; downloads in the background into `<userData>/updates/`; then shows one line
「新版本已就绪，重启即可更新」 with 「重启更新」. Nothing installs until that button is pressed. Errors are silent and
the current version keeps running. Development runs (not packaged) never check, unless `OPENWISES_UPDATE_FEED` points at a
loopback test server (the signature is still required).

## Releasing (0.2 and later)
1. Linux/Windows installers are built on xt (`tauri/`, container `ow-tauri-build:2`) and uploaded to `downloads/desktop/<version>/`.
2. Push tag `desktop-v<version>`: `.gitea/workflows/desktop-mac.yml` builds the mac apps on the Mac runner and hands them to the
   xt signer (`scripts/xt/openwises-desktop-publish`), which signs `latest.json`, `latest-tauri.json` and the `.sig` files with
   `ow-release` (the key never leaves xt) and uploads the version folder.
3. `openwises-desktop-publish promote <version>` makes it the live feed. The download page is `website/desktop/` in the openwises repo.
