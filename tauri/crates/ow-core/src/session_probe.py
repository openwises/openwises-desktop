"""Print the newest agent conversation id for a folder (OpenWises Desktop).

argv: agent (codex|claude), cwd, since (unix seconds). Reads only the agent's own
session files in the user's home; prints `openwises:session:<id>` or nothing.
"""
import glob
import json
import os
import re
import sys

ID = re.compile(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")


def newest(paths, since):
    out = []
    for p in paths:
        try:
            m = os.stat(p).st_mtime
        except OSError:
            continue
        if m >= since - 5:
            out.append((m, p))
    return [p for _, p in sorted(out, reverse=True)]


def codex(cwd, since):
    home = os.environ.get("CODEX_HOME") or os.path.expanduser("~/.codex")
    files = newest(glob.glob(os.path.join(home, "sessions", "*", "*", "*", "rollout-*.jsonl")), since)
    for p in files[:200]:
        try:
            with open(p, "r", encoding="utf-8", errors="replace") as f:
                first = json.loads(f.readline() or "{}")
        except (OSError, ValueError):
            continue
        meta = first.get("payload") if isinstance(first.get("payload"), dict) else first
        if os.path.normpath(str(meta.get("cwd", ""))) != os.path.normpath(cwd):
            continue
        sid = str(meta.get("id", "")) or (ID.findall(os.path.basename(p)) or [""])[-1]
        if ID.fullmatch(sid):
            return sid
    return None


def claude(cwd, since):
    d = os.path.join(os.path.expanduser("~/.claude/projects"), re.sub(r"[^A-Za-z0-9]", "-", cwd))
    for p in newest(glob.glob(os.path.join(d, "*.jsonl")), since)[:50]:
        sid = os.path.basename(p)[:-6]
        if ID.fullmatch(sid):
            return sid
    return None


def main(argv):
    if len(argv) != 3 or argv[0] not in ("codex", "claude"):
        return 2
    agent, cwd, since = argv[0], argv[1], float(argv[2])
    sid = codex(cwd, since) if agent == "codex" else claude(cwd, since)
    if sid:
        print("openwises:session:" + sid)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
