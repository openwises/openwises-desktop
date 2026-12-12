> 0.2: the engine is `tauri/crates/ow-sync` (Rust port with the same semantics and the same agent). Paths below that mention `src/sync` describe the removed 0.1 sources.

# Folder sync (local folder <-> cloud workspace)

Owner decision 2026-11-11: real-time two-way sync. Each folder picks one mode:
「本地与云端实时同步」(sync) / 「仅本地」(local) / 「仅云端」(cloud). One folder
picker, one mode choice, one status line (「已同步 · 刚刚」, 「有 1 个冲突，点此处理」).

## Engine choice

| Option | Bundling / license | Fit |
|---|---|---|
| Mutagen v0.18.1 (latest, 2025-02-24) | Repo is MIT, but since v0.17 **official release binaries include SSPL code** (`sspl/`: zstd, xxh128, fanotify watching, Linux platform code). Bundling official binaries would ship SSPL code in a commercial service. An MIT-only build (build script without `--sspl`) is allowed. | Go daemon + agent binaries per OS/arch to build, sign and ship in both the installer and the VS Code extension; two-way-safe conflicts are left in place with no keep-both action; no release in ~21 months. |
| Syncthing | MPL-2.0, bundleable | Device-ID pairing, its own listeners/relays/discovery; would need tunnelling through SSH and a daemon on the workspace. Too many concepts for the "as simple as possible" goal. |
| **Own engine (chosen)** | Our code | Plain Node (Desktop main process and VS Code extension share it) + a stdlib-only Python agent streamed over the user's existing SSH login. No native binaries, nothing to install on the workspace (python3 is already present on every instance). |

The engine keeps Mutagen's "two-way-safe" semantics.

## Semantics

- Three-way reconcile against the last synced base (`base-<id>.json` in app data, never inside the synced folder).
- A change on one side goes to the other side. Both sides changed the same way: nothing to copy.
- Deleted on one side, edited on the other: **the edit wins** (no unsynced work is deleted).
- Edited differently on both sides: **conflict**. Neither side is touched. The user picks 保留本地 / 保留云端 / 都保留. 都保留 renames the cloud version to `name (cloud 2026-11-11 1530).ext`, and both files then exist on both sides. A resolve is refused if either side changed after the conflict was shown.
- Every write and delete is guarded: the target must still match what the scan saw, otherwise the step is skipped and retried. Writes are atomic (temp file + rename). Folder deletes are never recursive: a folder that gained files on the other side is kept.
- Safety stops: local folder missing → paused. A side that suddenly becomes empty while ≥ 20 files were synced → paused, not mass-deleted.
- Renames are delete + create (content is re-sent).
- Default ignores: `.git/` (and `.hg/`, `.svn/`), `node_modules/`, `.venv/`, `venv/`, `__pycache__/`, `dist/`, `build/`, `out/`, `target/`, `.next/`, `.nuxt/`, `.turbo/`, `.parcel-cache/`, `.gradle/`, `.DS_Store`, `Thumbs.db`, `desktop.ini`, editor swap/backup files. `.git` is ignored like Mutagen's recommended VCS ignore: run Git on one side (the cloud workspace is recommended); syncing a live `.git` both ways corrupts repositories.
- Files over 50 MB are not synced and are listed: 「N 个大文件未同步（超过 50 MB）」. They are never deleted on the other side.
- Symlinks and special files are not synced.
- Near real time: local `fs.watch` (recursive) with a 400 ms debounce. The cloud agent polls the tree every 1 s and sends a change event. A full rescan runs every 30 s as a safety net.
- Offline: local edits accumulate. Reconnect uses backoff (1/2/5/10/30 s), then one pass catches both sides up.

## Transport and security

`ssh -T -o BatchMode=yes … <host> python3 -u -c '<bootstrap>'`: the user's own OpenSSH, `~/.ssh/config`, keys and `known_hosts`. BatchMode never prompts for anything and never accepts a changed host key (status 「云端主机密钥已变化，已暂停同步，请先核实」). The client streams `src/sync/agent.py` to the bootstrap, so the agent version always matches the client. The agent only accepts validated relative paths under the chosen cloud folder (relative cloud paths resolve under the home directory).

## Integration (done in the desktop integration branch)

- `src/workspace-sync.cjs` builds the `FolderSyncService` for SSH workspaces. The sync agent runs over the workspace's own SSH arguments (`SshWorkspaces.sshArgs`): the portal key with `IdentitiesOnly`, `StrictHostKeyChecking=yes` against the user's and the app's `known_hosts`, BatchMode, no forwarding. A folder can only be added when the workspace check is ready (server trusted); a changed server key pauses sync (「云端主机密钥已变化，已暂停同步，请先核实」).
- New folders sync to `<workspace folder>/<local folder name>` on the server.
- `src/main.cjs` registers the `sync:*` IPC through the sender-checked `handle`, loads saved folders after the window is up, starts engines in the background and stops them on quit. Removing a workspace stops its folder sync; files stay on both sides.
- `src/preload.cjs` exposes `desktop.folderSync` (list, strings, choose, setMode, remove, syncNow, resolve, onStatus).
- UI: the selected workspace panel shows the 「文件夹同步」 card (`ui/folder-sync-view.js`): 选择文件夹, one mode select per folder, one status line (click: sync now, or open the conflicts), 保留本地 / 保留云端 / 都保留, 停止同步此文件夹. Text follows the system language (zh/en).

## Tests

`test/folder-sync.test.cjs` (20 cases): planner, ignores, strings, and real two-folder sync through the agent over a loopback pipe and over a throwaway local `sshd` (pinned host key, wrong-host-key refusal). It covers create/modify/delete/rename on both sides, the three conflict choices, stale-resolve refusal, delete-vs-edit, ignores and the large-file cap, the exec bit, offline + reconnect catch-up, restart from the saved base, mass-delete stops, and watcher-driven real time. The sshd case is skipped when `sshd` is not installed.

`test/workspace-sync.test.cjs`: target from a ready workspace only, hardened transport arguments, IPC channels, workspace removal. `npm run test:ssh-e2e` also syncs a folder both ways through a real sshd with the workspace login and checks the pause on a rotated server key.

Not done: native Windows/macOS acceptance (Windows has no exec bit, and `fs.watch` recursive behaves differently).
