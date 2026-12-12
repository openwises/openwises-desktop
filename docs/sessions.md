# Desktop 0.3.0 「会话」: many conversations, many project roots

Owner request (11-20): 「desktop 如何实现多个对话，多个根目录」. He wants it to work like the
session sidebar in the official Claude desktop app.

## Model
- A **session** is: node (subscription) + agent (Claude / Codex) + model + project root (a
  project, or the whole workspace) + the agent's own **conversation id**.
- Any number of sessions can run at once. Each one runs in its own terminal tab with its own
  root.
- The session list is the main navigation of the 「Claude / Codex」 panel. It shows:
  - "进行中 · N" (Active · N), a search box, and a filter (all / running / Claude / Codex /
    this node / this project);
  - 「新对话」 and 「新建分组」;
  - groups of sessions, newest first. Each row has the name, the agent, the project, a
    relative time, and a live dot while its process runs;
  - an 「已归档」 group at the end, folded.
- Row actions: rename, move to a group, archive or unarchive, remove from the list.
  Removing a row never deletes the agent's own history on the node.
- 「新对话」 asks for the agent, the project (or whole workspace) and the model, then starts
  the agent in that root.

## Conversation ids and resume
- After an agent starts, Desktop reads the conversation id from the node: the newest session
  file the agent wrote for that cwd since the start.
  - Codex: `$CODEX_HOME/sessions/**/rollout-*.jsonl`, matched by the `cwd` in its first line.
  - Claude: `~/.claude/projects/<cwd with non-alphanumerics as ->/<id>.jsonl`.
- Desktop reads it again whenever the tab ends, and stores it with the session.
- Reopening an old session runs `codex resume <id>` or `claude --resume <id>` in the same root.
  Without an id it falls back to `codex resume --last` / `claude --continue`.
- A model switch in a running tab uses the same path, with the id when Desktop has one.
- The project guard takes a fifth argument: `resume` (last) or `resume:<id>`.
- The node launcher must accept `resume <id>` for Codex (node 1.0.10 and later).
  Claude passes through unchanged.

## Where the data lives
- Session metadata (names, groups, ids, roots, models) is stored on this computer, in the app's
  local storage.
- When 对话 (chat) is set up for that node, a copy also goes into the user's cloud workspace as
  the end-to-end encrypted chat cache `agent-sessions` (the same vault and rule as 对话: E2E,
  never on the centre). On another computer the list comes back from there.
- The conversation content itself always stays in the agent's own files in the cloud workspace.
