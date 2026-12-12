"""Enter a native-resolved workspace without following symlinks, then exec.

The fixed argv is base, target, kind, model. The caller has already loaded the
workspace login environment; no renderer command, shell snippet or cwd is used.
"""
import os
import re
import stat
import sys


def checked_path(value):
    return (isinstance(value, str) and value.startswith("/") and
            not value.startswith("//") and os.path.normpath(value) == value and
            "\\" not in value and all(ord(c) >= 32 and ord(c) != 127 for c in value))


def directory_fd(path):
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
    fd = os.open("/", flags)
    try:
        for part in path.split("/")[1:]:
            if part:
                try:
                    nxt = os.open(part, flags, dir_fd=fd)
                except PermissionError:
                    # Node 1.0.28: /var/lib/openwises/ws is 0711 (search only).
                    if not getattr(os, "O_PATH", 0):
                        raise
                    nxt = os.open(part, os.O_PATH | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=fd)
                os.close(fd)
                fd = nxt
        return fd
    except BaseException:
        os.close(fd)
        raise


def model_ok(kind, model):
    if not model:
        return True
    if not re.fullmatch(r"[A-Za-z0-9._:/@-]{1,128}", model):
        return False
    lower = model.lower()
    if kind == "claude":
        return (lower.startswith("claude/") and len(lower) > 7) or (lower.startswith("claude-") and len(lower) > 7)
    if kind == "codex":
        if lower.startswith("codex/"):
            return len(lower) > 6
        base = lower[7:] if lower.startswith("openai/") else lower
        return base.startswith("gpt-") or any(base == x or base.startswith(x + "-") for x in ("o1", "o3", "o4"))
    return False


def shell_path():
    candidate = os.environ.get("SHELL", "/bin/sh")
    try:
        if checked_path(candidate) and stat.S_ISREG(os.stat(candidate).st_mode) and os.access(candidate, os.X_OK):
            return candidate
    except OSError:
        pass
    return "/bin/sh"


def run(args):
    if len(args) not in (4, 5, 6, 7):
        raise ValueError("arguments")
    resume = None
    perm = None
    mcp = None
    for extra in args[4:]:
        if extra == "resume" and resume is None:
            resume = "last"
        elif extra.startswith("resume:") and resume is None and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]{7,63}", extra[7:]):
            resume = extra[7:]
        elif extra.startswith("perm:") and perm is None and extra[5:] in ("acceptEdits", "plan", "bypassPermissions"):
            perm = extra[5:]
        elif (extra.startswith("mcp:") and mcp is None and "/ow-desk/" in extra and ".." not in extra
              and re.fullmatch(r"/[A-Za-z0-9._/-]{1,190}\.json", extra[4:])):
            mcp = extra[4:]
        else:
            raise ValueError("arguments")
    base, target, kind, model = args[:4]
    if kind not in ("claude", "codex"):
        resume = None
    if kind != "claude":
        perm = None
        mcp = None
    if (not checked_path(base) or not checked_path(target) or
            not (target == base or target.startswith(base.rstrip("/") + "/")) or
            kind not in ("claude", "codex", "shell") or not model_ok(kind, model)):
        raise ValueError("arguments")
    base_fd = directory_fd(base)
    target_fd = None
    try:
        target_fd = os.dup(base_fd)
        flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
        for part in target[len(base):].lstrip("/").split("/"):
            if part:
                nxt = os.open(part, flags, dir_fd=target_fd)
                os.close(target_fd)
                target_fd = nxt
        os.fchdir(target_fd)
    finally:
        os.close(base_fd)
        if target_fd is not None:
            os.close(target_fd)
    if kind == "shell":
        # The caller's outer login shell already supplied the environment.
        # Re-running a login profile here can move away from the selected cwd.
        shell = shell_path()
        os.execv(shell, [shell])
    # resume: continue the last conversation in this folder on the chosen model.
    if resume is None:
        again = []
    elif kind == "codex":
        again = ["resume", "--last" if resume == "last" else resume]
    else:
        again = ["--continue"] if resume == "last" else ["--resume", resume]
    os.execvp(kind, [kind] + again + (["--model", model] if model else []) + (["--permission-mode", perm] if perm else []) +
              (["--mcp-config", mcp, "--allowedTools", "mcp__ow_desk"] if mcp else []))


if __name__ == "__main__":
    try:
        run(sys.argv[1:])
    except (OSError, ValueError):
        sys.stderr.write("OpenWises: project workspace unavailable\n")
        sys.exit(1)
