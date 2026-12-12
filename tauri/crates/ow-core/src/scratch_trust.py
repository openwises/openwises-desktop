# 0.3.58 local-first: a conversation without a folder runs in its own new scratch folder; Claude Code asks
# "Do you trust this folder?" for every new folder. The scratch folder and its parent are marked trusted in
# ~/.claude.json once (read, set, write to a temp file, rename; nothing else in the file changes).
# 0.3.64: the same for Codex: [projects."<scratch folder>"] trust_level = "trusted" in ~/.codex/config.toml
# (only on a seat that has Codex; entries of scratch folders that no longer exist are dropped, so the file
# does not grow with every chat). Each part is best effort and never stops the other or the launch.
import json, os, sys


def write_atomic(p, body, mode=0o600):
    t = p + ".ow-trust-tmp"
    fd = os.open(t, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, mode)
    with os.fdopen(fd, "w") as f:
        f.write(body)
    os.replace(t, p)


def claude_trust(d):
    p = os.path.join(os.path.expanduser("~"), ".claude.json")
    try:
        with open(p) as f:
            j = json.load(f)
    except FileNotFoundError:
        j = {}
    except Exception:
        return
    if not isinstance(j, dict):
        return
    pr = j.setdefault("projects", {})
    changed = False
    for k in (d, os.path.dirname(d)):
        e = pr.setdefault(k, {})
        if isinstance(e, dict) and not e.get("hasTrustDialogAccepted"):
            e["hasTrustDialogAccepted"] = True
            changed = True
    if changed:
        body = json.dumps(j, indent=2)
        if os.path.islink(p):
            with open(p, "w") as f:
                f.write(body)
        else:
            write_atomic(p, body)


def codex_trust(d):
    cdir = os.path.join(os.path.expanduser("~"), ".codex")
    p = os.path.join(cdir, "config.toml")
    if not os.path.isdir(cdir) or os.path.islink(p) or '"' in d or "\\" in d or "\n" in d:
        return
    try:
        with open(p) as f:
            text = f.read()
        mode = os.stat(p).st_mode & 0o777
    except FileNotFoundError:
        text, mode = "", 0o600
    head = '[projects."%s"]' % d
    prefix = '[projects."%s/' % os.path.dirname(d)
    out, skip, changed = [], False, False
    for ln in text.split("\n"):
        s = ln.strip()
        if s.startswith("["):
            skip = False
            if s.startswith(prefix) and s.endswith('"]'):
                path = s[len('[projects."'):-2]
                if path != d and not os.path.isdir(path):
                    skip, changed = True, True
                    continue
        if not skip:
            out.append(ln)
    body = "\n".join(out)
    if head not in body:
        if body and not body.endswith("\n"):
            body += "\n"
        body += '\n%s\ntrust_level = "trusted"\n' % head
        changed = True
    if changed:
        write_atomic(p, body, mode)


d = sys.argv[1]
for part in (claude_trust, codex_trust):
    try:
        part(d)
    except Exception:
        pass
