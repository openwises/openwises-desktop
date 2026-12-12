# OpenWises Desktop 0.2 — Chat (对话)

Owner approval 2026-11-11 (「要加，现在就加」). Native chat in the Tauri app, built for
OpenWises: own crate `tauri/crates/ow-chat`, own UI module `tauri/ui/chat/`, the
commands in `tauri/app/src/chat.rs`.

## What the user gets

- 「对话」 in the sidebar: conversation list (search, rename, pin, delete, newest first,
  pinned on top), message view with streaming, Markdown with code highlighting and copy,
  model picker (the models the seat's gateway lists), stop / regenerate / edit the last
  message, attachments (images ≤ 5 MB, text files ≤ 512 KB; button, paste, drag and drop),
  a folded per-conversation system prompt.
- 「对话设置」 (also linked from Settings): 同步到本机 (visible toggle, default on),
  保留时间 (永久 / 30 天 / 90 天), 记忆 (on/off, list with add / edit / forget), 新设备
  (approve or deny another device's key request after comparing a 6-digit code).
- Delete = delete everywhere (this computer, the cloud workspace, other devices).
  Export a conversation to Markdown. After a subscription ends the history stays
  readable from the local copy (when 同步到本机 is on) and sending is disabled.

## Where data lives (owner clarification 11-11)

- **Primary: the user's own cloud workspace**, `~/.openwises/` on the node:
  `chats/<conv>/conv.owc`, `chats/<conv>/<msg>.msg.owc`, `chats/<conv>/<att>.att.owc`,
  `chats/settings.owc`, `chats/keycheck.owc`, `memory/<id>.mem.owc`, `cache/<name>.owc`
  (the model list). Folder 0700, files 0600, written to a private staging folder and
  renamed into place. Everything travels as tar over the existing hardened workspace SSH
  connection; nothing is staged on the local disk.
- **Local copy only with 同步到本机 on**: the same sealed files under the app data folder
  (`chat/<subscription>/`). Turning it off deletes the local copy. With it off nothing is
  written locally; the decrypted working set, the search index and rendered Markdown exist
  only in memory.
- Caches (model list) follow the same rule. Search runs over decrypted text in memory.

## Encryption

- One random 256-bit data key per OpenWises account, in the OS keychain
  (`com.openwises.desktop` / `chat-key:<account id>`); when no keychain service runs
  (headless Linux) an owner-only file, the same rule as the sign-in tokens.
- Each object is `OWE1 | key id (8) | nonce (24) | XChaCha20-Poly1305 ciphertext`
  (RustCrypto `chacha20poly1305`), associated data = magic, key id and the object's path,
  so a changed, moved or swapped file is refused. Objects that fail are skipped and
  reported, never trusted. The node owner and the platform see only sealed files.
- `chats/keycheck.owc` tells a device whether its key is the account's key before it
  reads or writes anything else (new / matches / need key / mismatch).

## Sync and conflicts

- Every record carries `updated` (ms) and the device id; the larger pair wins
  (last writer per message id). Deleting writes a tombstone; a deleted conversation is
  final (its message and attachment files are removed, the tombstone holds no content).
- Pull lists the workspace and fetches only files whose time/size changed; push seals
  pending changes and writes them to the workspace, then to the local copy. A failed
  workspace write keeps the changes pending. Changes made offline (local copy) are pushed
  on the next connection. The window pulls every 30 s while the chat is open.
- Retention removes conversations with no new message for 30 / 90 days on all devices
  (pinned ones are kept); 0 = keep forever (default).

## Model calls (through the workspace)

- Owner rule "API calls only from the workspace": the app reads the gateway settings the
  workspace already has (`ANTHROPIC_BASE_URL`, `OPENAI_BASE_URL` and the seat key from the
  managed block in `~/.profile`; the key stays in memory only) and opens an SSH forward
  from the workspace: `ssh -N -L` to an IP gateway address (e.g. `http://127.0.0.1:3427`
  on the node), or `ssh -N -D` (SOCKS, names resolved in the workspace, TLS end to end)
  for a named gateway. Same hardened options and pinned server key as Connect.
- Claude models use the Messages API (`/v1/messages`), others the Responses API
  (`{OPENAI_BASE_URL}/responses`). Both stream (SSE).
- Prompt caching: from about 2 048 estimated prompt tokens the last block of the newest
  turn (and a long system prompt) carries `cache_control: {"type":"ephemeral"}`; each
  reply shows input / output tokens and how many came from the cache, which is how a node
  gateway's passthrough can be checked. Responses-style models cache prefixes themselves.
- Compaction: when the prompt reaches 75 % of the model's context window, older turns are
  summarized by the same model (newest turns kept verbatim, ≤ 35 % of the window), the
  summary is stored (sealed) with the conversation and sent in the system text, and the
  user sees one line 「对话较长，较早的消息已自动总结…」. Originals stay in the history.

## Memory

- Per-account notes, sealed like conversations (`memory/`). When memory is on, the notes
  and a short instruction go into the system text. The assistant may end a reply with
  `[[remember: …]]`; the app hides that line and shows 「记住：…？ 记住 / 不用」; only
  confirmed notes are saved. Settings list them with edit and forget.

## New device

See `OpenWises/openwises` `docs/desktop-api.md` §3.5 (centre relay, branch
`claude/desktop-keyhandoff-center-20261111`). The new device shows a 6-digit code; the
signed-in device shows the code of the public key it received; approve only when they
match. X25519 + HKDF-SHA256 + XChaCha20-Poly1305; the centre stores only public keys and
the envelope for 10 minutes. 「没有其他设备了？用新密钥重新开始」 deletes the unreadable
old history and starts over (confirmation required).

## Integration points

- `tauri/Cargo.toml`: workspace member `crates/ow-chat`.
- `tauri/app/Cargo.toml`: `ow-chat`, `zeroize`.
- `tauri/app/src/lib.rs`: `mod chat;`, `app.manage(chat::ChatState::default())`, the
  `chat::*` / `memory_*` commands in `generate_handler!`.
- `tauri/app/src/chat.rs` uses `services` (`access_token`, `with_api`, `state.conn`), the
  SSH rules in `ow_core::ssh` (`ssh_args`, `forward_args`), `nodes::fetch_subscriptions`.
- `tauri/ui/index.html`: `chat/markdown.js` before `chat/chat.js`. The module merges its
  strings into `i18n.STRINGS` and adds `chat/chat.css` itself; it appends a card to
  Settings.
- `tauri/ui/app.js` `runScript`: unknown steps go to `owChat.script` (debug builds only,
  for the screenshot run).
- Sign-in scope: add `keys:handoff` to `ow_core::pkce::SCOPES` **after** the centre branch
  is deployed (the live centre refuses unknown scopes). Until then the new-device request
  shows 「需要重新登录一次以允许转交对话密钥」.

## Tests

- `cargo test -p ow-chat`: crypto round trip, wrong key, path binding, every bit flip;
  vault list/search/export/retention; two devices merging over one workspace (last writer,
  tombstones, stale edits after delete), memory and settings sync, tampered and foreign
  objects skipped, local copy and offline delete, the real workspace shell scripts against
  a temporary HOME; SSE parser under every chunking, Messages and Responses streams, stop
  mid-stream, refusals, SOCKS route with remote name resolution, cache markers; compaction
  planning; key handoff round trip, relay key swap, tampering.
- `sh e2e/chat-gui.sh <debug binary> <out>` (container `ow-tauri-build:1`): real sign-in,
  pinned-key SSH, history sealed into a throwaway workspace, the model call through the SSH
  forward to a test gateway listening only on the node loopback, memory confirm, caching
  markers on a long prompt, and the new-device handoff between two app instances.
  Screenshots zh/en, light/dark.
