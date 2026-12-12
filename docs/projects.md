# Desktop 「项目」: a local folder as the project root (0.2.13)

Owner request: like the official Claude apps, the user picks a local folder and Claude / Codex
work with it as the project root. Evaluate whether this should merge with upload/download and sync.

## Decision
- **A project is a synced folder.** 「打开本地文件夹」 opens the native folder picker. The folder is
  synced in real time, both ways, with `<workspace>/<folder name>` on the node, using the existing
  sync engine (ow-sync): conflicts are never overwritten, mass deletions pause, and you resolve
  conflicts with keep local / keep cloud / keep both.
  Claude, Codex, the shell, 「文件」 and 「在 VS Code 中打开」 start in that cloud folder.
  AI still runs on the node; nothing runs locally.
- **「文件夹同步」 is merged into projects.** Every sync folder is a project. The detail page shows one
  project list: most recently used first, plus 「整个工作区（不选项目）」. The old tab is now
  「项目设置」, where you set the mode (实时同步 / 仅本地 / 仅云端), resolve conflicts or remove a project.
- **「文件」 stays** as the browser for the cloud side: one-off upload, download, rename and delete.
  It opens inside the selected project.
- **Cloud location stays `<workspace>/<name>`, not `projects/<name>`.** Existing sync folders already
  live there, and the native guard (`app/src/sync.rs selected_root`) binds a project to exactly that
  path. Moving them would mean moving user data on the node for no gain. A name clash with another
  local folder is refused (`REMOTE_EXISTS`).
- **Migration needs no step.** Saved folder-sync entries (`folder-sync/folders.json`) are listed as
  projects unchanged: same ID, mode and conflict base. Entries saved before 0.2.7, which have no key
  fingerprint, still need one native re-selection (the 0.2.7 rule); that keeps their ID and mode.

## Large folders and exclusions
- Not synced by default: `.git`, `node_modules`, `.venv`/`venv`, caches, build outputs
  (`dist`, `build`, `target`, …) and files over 50 MB (listed as 「大文件未同步」).
- **`.gitignore`:** the project's root `.gitignore` is read when its sync starts, and applies to both
  sides. Supported forms: `name`, `name/`, `*.ext`, `a/b`, `**/x`, `x/**`. Lines with `!` negations,
  `[...]` classes or a `**` in the middle are skipped. A leading `/` is read as "any depth", which is
  slightly broader than git. Nested `.gitignore` files are not read. Changes take effect at the next
  start, for example after switching the mode or restarting the app.
- **Size warning:** before the first upload, the picker counts what would be synced. Above 20,000
  files or 2 GB, the folder is added without syncing (mode 仅本地). The window then asks
  「这个文件夹较大…现在开始同步吗？」; if you decline, 「开始同步」 stays on the project.
- **Progress:** while syncing, the status line shows 「正在同步 done/total…」 (engine `Status.progress`).
- 「打开 Claude」 is enabled only once the project has synced with no conflicts or errors, or when its
  mode is 仅云端.

## Code
- `crates/ow-sync`: `ignore::gitignore_patterns` / `project_ignores`, `local::estimate`, `Status.progress`.
- `app/src/sync.rs`: `sync_choose` returns `sizeWarning` and starts large folders as local only.
- `ui/project-view.js` (the list, 「打开本地文件夹」, 「打开 Claude / Codex」, large folder prompt),
  `ui/sync-view.js` (project settings, progress line), `ui/app.js` (`openAgent`).
- Tests: `ui-test/project-view.test.cjs`, `ui-test/renew-language.test.cjs`, plus Rust unit tests in
  `ignore.rs`, `local.rs` and `app/src/sync.rs`.

## Also in 0.2.13
- The renewal button on each subscription card shows one of three labels:
  - 「恢复续费」 when the buyer cancelled renewal;
  - 「续费」 when the seat has ended, or ends within 7 days without renewal;
  - 「续费管理」 otherwise.

  Each one opens the existing centre page (the subscriptions page, or the renew/checkout link).
- A language test walks the 我的节点 / 全球节点列表 / 设置 views in both languages. In English it fails
  on any Chinese text; in Chinese it fails on any English server label. It also fails if a key is
  missing in either language.
