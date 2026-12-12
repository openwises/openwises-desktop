# OpenWises Desktop 0.2 (Rust + Tauri 2)

Owner decision 2026-11-11: the whole app moves to Rust. 0.2.0 lives in `tauri/`; the Electron
sources (`src/`, `ui/`) stay until parity is confirmed, then they are removed.

## Layout
- `tauri/app/` – the Tauri app crate (window, commands). `tauri.conf.json`, icons from `build/icon.png`.
- `tauri/crates/ow-core/` – sign-in (OAuth PKCE, loopback redirect), desktop API v1 client
  (`OpenWises/openwises` `docs/desktop-api.md`), SSH rules, update feed checks, usage bar data.
- `tauri/crates/ow-sync/` – folder sync engine, a Rust port of `src/sync` with the same semantics,
  base file format and the same streamed Python agent (`agent/agent.py`, byte-identical).
- `tauri/crates/ow-release/` – signs the update feeds with the release key.
- `tauri/ui/` – the window (plain HTML/CSS/JS, site look and 中文/English from 0.1.1, xterm.js vendored by `npm run vendor`).
- `tauri/e2e/` – GUI end-to-end run with screenshots (fake centre + throwaway sshd).

## What the app does
1. Sidebar: 我的节点 / (对话) / 浏览节点 / 设置, language switch, light/dark (system by default).
2. 「用 OpenWises 登录」: system browser, PKCE S256, loopback `http://127.0.0.1:<port>/callback`
   (one shot, state checked), refresh token rotation, sign-out revokes. Tokens are kept in the OS
   keychain; without a keychain service (headless Linux) in an owner-only file in the app data folder.
3. My nodes: the subscriptions; per node 「连接」: workspace document → local key matched by the
   registered fingerprint (`~/.ssh/*.pub`, private keys never read) → the server key must match a
   fingerprint the centre pinned (or, when none is pinned, the user confirms the shown fingerprint) and is
   stored only in the app's own known_hosts → a check command. System `ssh` with BatchMode,
   StrictHostKeyChecking=yes, IdentitiesOnly, no forwarding. No key yet: 「生成并登记密钥」 creates
   `~/.ssh/id_openwises`, copies the public key and opens the centre's key page.
4. Claude / Codex tabs: xterm.js + a local PTY running `ssh -tt` into the workspace; `claude`, `codex`
   or a login shell run there with the node gateway the workspace already has.
   Model per tab: the 「模型」 list holds the models the seat allows (the node gateway's `/v1/models`,
   asked from inside the workspace with the workspace's own key, which never leaves the workspace and is
   never on a command line). The selector filters that list for the chosen Claude or Codex agent.
   A selected model is passed through the node's controlled `--model` argument; both default and
   selected-model tabs use the node-managed CLI profile. No per-tab `CODEX_HOME` or temporary
   provider configuration is created, and selecting a model does not rewrite the saved default.
   Models with weak tool calling (small built-in list) are labelled
   「对话推荐，写代码一般」.
5. Paste an image into a tab: it is uploaded to `~/.openwises/paste/<date>/` (owner-only) and its path
   is typed into the tab.
6. Usage bar: per AI family 5-hour and weekly percent from the centre, reset times and fresher numbers
   from `~/.openwises/usage.json` in the workspace when the node writes it, and the end date.
7. Folder sync (same engine semantics as 0.1), Browse nodes with 「购买」 (opens
   the centre's checkout).
   A project can select an existing native-picked folder, retaining its synchronization mode and
   conflict handling. New terminals, Files and VS Code share the same verified cloud project root.
   Local-only folders are kept local; cloud tools require cloud mode or a completed, conflict-free
   two-way synchronization. An unavailable project never silently falls back to the full workspace.
8. Updates: see below.

## Install / takeover of 0.1.x
- Linux: the deb is `openwises-desktop` (binary `/usr/bin/openwises-desktop`, `openwises-desktop.desktop`,
  `Exec=openwises-desktop %u`) and `Replaces: openwises-desktop (<< 0.2.0)`; `dpkg -i` over 0.1.1 upgrades in place
  and removes the old `/opt/OpenWises Desktop` (verified in a container).
- Windows: on first start 0.2 looks for the 0.1.x per-user install in the uninstall registry (DisplayName
  "OpenWises Desktop", version 0.1.x, uninstaller "Uninstall OpenWises Desktop.exe"), runs it silently in place,
  removes its folder and entry, and restores the "OpenWises Desktop.lnk" shortcuts the old uninstaller removed
  (`app/src/legacy.rs`, logic unit-tested). Personal data is kept. Runs once (marker in the app data folder).
- Language switch labels are 「中文」 / "EN" everywhere; `e2e/check-lang-labels.sh` fails on "English".

## Updates (same key and feed as 0.1.1, docs/update-feed.md)
- `latest.json` (ed25519 envelope) lists the 0.2.0 installers, so 0.1.1 updates into 0.2.0:
  mac `app-zip`, Windows NSIS (`/S`), AppImage, deb (download only).
- 0.2.x itself uses the Tauri updater with `latest-tauri.json` in the same folder; its file
  signatures are minisign signatures made from the same ed25519 release key (`ow-release`), and the
  public key in `tauri.conf.json` is that key in minisign form (`ow-release pubkey`).
- `ow-release sign --key /opt/openwises-work/.desktop-update-key --version 0.2.0 --dir <folder>` writes
  both feeds, the `.sig` files and SHA256SUMS. The private key never leaves xt.

## Integration points (chat module)
- Sidebar entry 「对话」/"Chat" (`data-view="chat"`) is hidden until the chat module defines
  `window.owChat = { mount(root, { ow, i18n, app }), show(), relabel() }` in `tauri/ui/chat/chat.js`.
  It shares the bridge (`ow.invoke/listen/channel`), i18n (`i18n.t`, add keys to `i18n.js`) and the theme tokens in `style.css`.
- Rust: `app/src/services.rs` re-exports the signed-in session (`access_token`, `with_api`), the checked
  workspace connection (`state.conn(sub_id)`, `ssh_run`) and `port_forward(state, sub_id, host, port)`
  (loopback `ssh -N -L` over the same hardened options) for reaching the node gateway from the workspace.
  Register new commands in `lib.rs` `generate_handler!`.
- The chat module itself (storage, encryption, gateway, key handoff): `docs/desktop-chat.md`.

## Build and test (the build host, container `ow-tauri-build:1`)
- `cargo test --workspace` (sync, PKCE/OAuth, API, SSH rules incl. a real sshd e2e, update feeds, usage).
- `sh e2e/run-gui.sh <debug binary> <out>`: sign-in through the loopback redirect, pinned-key connect,
  terminals, browse, settings; screenshots zh/en, light/dark.
- `npm ci && npm run build` for installers (see packaging notes in the PR).

## macOS builds (CI on the owner's Mac)
- Runner: on the Mac (Apple silicon), as the normal user:
  `curl -fsSL https://openwises.com/downloads/tools/mac-runner-setup.sh | bash -s -- <REGISTRATION_TOKEN>`
  (same file as `scripts/mac-runner-setup.sh`). It needs the Xcode Command Line Tools, installs Gitea runner
  5.2.4 (sha256 pinned), rustup with `aarch64-apple-darwin` + `x86_64-apple-darwin` and Node 22 (checksum
  checked), registers with label `macos:host` and keeps the runner alive with a LaunchAgent. The token is a one-time registration token, never stored
  in the repo; on xt: `docker exec -u git gitea gitea actions generate-runner-token --scope OpenWises/openwises-desktop`.
- Workflow `.gitea/workflows/desktop-mac.yml` (tag `desktop-vX.Y.Z` or manual run): builds both
  architectures, signs with the stable self-signed OpenWises identity (fixed designated requirement, scripts/mac-designated-requirement.txt), makes `OpenWises-Desktop-X.Y.Z-mac-<arm64|x64>.{dmg,zip,app.tar.gz}`
  and uploads them as a run artifact. The publish job (xt runner) hands them to the root-side signer
  through `/var/lib/openwises-actions/desktop-inbox`; no credentials are involved.
- Signer `scripts/xt/openwises-desktop-publish` (installed with `scripts/xt/install.sh <ow-release>`;
  systemd path unit): requires the tag to point at the built commit, refuses to replace a different
  installer of an already published version, merges with the Linux/Windows installers already in the
  version folder, runs `ow-release sign` with the release key and uploads to
  `https://openwises.com/downloads/desktop/X.Y.Z/`. The live feed is switched only by hand:
  `openwises-desktop-publish promote X.Y.Z` (as root on xt).
- Ad-hoc signed apps are not notarized: on first start macOS asks the user to allow the app
  (right-click → Open, or System Settings → Privacy & Security).
