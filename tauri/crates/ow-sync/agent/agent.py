# OpenWises Sync remote agent.
#
# Runs on the user's cloud workspace over the SSH session the client opens
# (python3 standard library only, no installation needed: the client streams
# this file through the bootstrap in remote-replica.cjs). Speaks newline-
# delimited JSON on stdin/stdout. All paths are relative to the sync root and
# validated; mutations are guarded by the entry the client expects to find.
import base64
import contextlib
import ctypes
import errno
import hashlib
import json
import os
import re
import stat
import sys
import threading
import time

AGENT_VERSION = 1
CHUNK = 512 * 1024

_out_lock = threading.Lock()
_out = sys.stdout.buffer


def emit(obj):
    data = (json.dumps(obj, separators=(",", ":")) + "\n").encode("utf-8")
    with _out_lock:
        _out.write(data)
        _out.flush()


class AgentError(Exception):
    def __init__(self, code, message=""):
        Exception.__init__(self, message or code)
        self.code = code


def glob_re(glob):
    out = ""
    for ch in glob:
        if ch == "*":
            out += "[^/]*"
        elif ch == "?":
            out += "[^/]"
        else:
            out += re.escape(ch)
    return re.compile("^" + out + "$")


def compile_ignores(patterns):
    dir_names, base_globs, anchored = [], [], []
    for raw in patterns or []:
        p = str(raw).strip()
        if not p or p.startswith("#"):
            continue
        if p.endswith("/") and "/" not in p[:-1]:
            dir_names.append(glob_re(p[:-1]))
        elif "/" not in p:
            base_globs.append(glob_re(p))
        else:
            anchored.append(glob_re(p.strip("/")))

    def ignored(rel, is_dir):
        base = rel.rsplit("/", 1)[-1]
        if is_dir and any(r.match(base) for r in dir_names):
            return True
        if any(r.match(base) for r in base_globs):
            return True
        return any(r.match(rel) for r in anchored)

    return ignored


def check_rel(rel):
    if (not isinstance(rel, str) or not rel or rel.startswith("/") or "\\" in rel or "\0" in rel
            or any(s in ("", ".", "..") for s in rel.split("/"))):
        raise AgentError("BAD_PATH", "invalid relative path")
    return rel


def same(a, b):
    if not a or not b:
        return not a and not b
    if a.get("t") != b.get("t"):
        return False
    if a["t"] == "d":
        return True
    return a.get("h") == b.get("h") and bool(a.get("x")) == bool(b.get("x"))


DIR_FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC


# Node 1.0.28: /var/lib/openwises/ws is root 0711 (search only): a component that cannot be read is
# passed with O_PATH (Linux); the account directory itself is group-readable.
PATH_FLAGS = getattr(os, "O_PATH", 0) | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC

def open_component(name, parent):
    try:
        return os.open(name, DIR_FLAGS, dir_fd=parent)
    except PermissionError:
        if not getattr(os, "O_PATH", 0):
            raise
        return os.open(name, PATH_FLAGS, dir_fd=parent)

def directory_fd(path, create=False):
    """Pin every root component; never resolve a symbolic-link directory."""
    if not os.path.isabs(path) or os.path.normpath(path) != path or "\\" in path or "\0" in path:
        raise AgentError("BAD_PATH", "invalid root")
    fd = os.open("/", DIR_FLAGS)
    try:
        for part in path.split("/")[1:]:
            if part:
                try:
                    child = open_component(part, fd)
                except FileNotFoundError:
                    if not create:
                        raise
                    try:
                        os.mkdir(part, 0o755, dir_fd=fd)
                    except FileExistsError:
                        pass
                    child = os.open(part, DIR_FLAGS, dir_fd=fd)
                os.close(fd)
                fd = child
        return fd
    except BaseException:
        os.close(fd)
        raise


def plain_file(parent, name):
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=parent)
    if not stat.S_ISREG(os.fstat(fd).st_mode):
        os.close(fd)
        raise AgentError("BAD_PATH", "not a regular file")
    return fd


def rename_exclusive(source_parent, source, destination_parent, destination):
    libc = ctypes.CDLL(None, use_errno=True)
    if sys.platform.startswith("linux") and hasattr(libc, "renameat2"):
        fn, flag = libc.renameat2, 1
    elif sys.platform == "darwin" and hasattr(libc, "renameatx_np"):
        fn, flag = libc.renameatx_np, 4
    else:
        raise AgentError("UNSUPPORTED", "exclusive rename is unavailable")
    fn.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
    fn.restype = ctypes.c_int
    if fn(source_parent, os.fsencode(source), destination_parent, os.fsencode(destination), flag):
        code = ctypes.get_errno()
        if code == errno.EEXIST:
            raise AgentError("EXISTS", destination)
        raise OSError(code, os.strerror(code))


class Agent(object):
    def __init__(self):
        self.root = None
        self.root_fd = None
        self.root_lock = threading.RLock()
        self.ignored = compile_ignores([])
        self.max_bytes = 50 * 1024 * 1024
        self.cache = {}
        self.uploads = {}
        self.watch_stop = None

    # -- helpers -----------------------------------------------------------
    def hashed(self, rel, fd):
        st = os.fstat(fd)
        signature = (st.st_size, st.st_mtime_ns, st.st_ctime_ns, st.st_dev, st.st_ino)
        c = self.cache.get(rel)
        if c and c[0] == signature:
            return c[1], st
        h = hashlib.sha256()
        while True:
            block = os.read(fd, 128 * 1024)
            if not block:
                break
            h.update(block)
        value = h.hexdigest()
        self.cache[rel] = (signature, value)
        return value, st

    def root_copy(self):
        with self.root_lock:
            self.need_root()
            return os.open(".", DIR_FLAGS, dir_fd=self.root_fd)

    @contextlib.contextmanager
    def parent(self, rel, create=False):
        parts = check_rel(rel).split("/")
        fd = self.root_copy()
        try:
            for component in parts[:-1]:
                try:
                    child = os.open(component, DIR_FLAGS, dir_fd=fd)
                except FileNotFoundError:
                    if not create:
                        raise
                    try:
                        os.mkdir(component, 0o755, dir_fd=fd)
                    except FileExistsError:
                        pass
                    child = os.open(component, DIR_FLAGS, dir_fd=fd)
                os.close(fd)
                fd = child
            yield fd, parts[-1]
        finally:
            os.close(fd)

    def entry_in(self, parent, name, rel):
        try:
            st = os.stat(name, dir_fd=parent, follow_symlinks=False)
        except (FileNotFoundError, NotADirectoryError):
            return None
        if stat.S_ISDIR(st.st_mode):
            return {"t": "d"}
        if not stat.S_ISREG(st.st_mode):
            return {"t": "other"}
        fd = plain_file(parent, name)
        try:
            h, st = self.hashed(rel, fd)
            return {"t": "f", "s": st.st_size, "x": bool(st.st_mode & 0o100), "h": h}
        finally:
            os.close(fd)

    def entry_at(self, rel):
        try:
            with self.parent(rel) as (parent, name):
                return self.entry_in(parent, name, rel)
        except (FileNotFoundError, NotADirectoryError):
            return None

    def guard_in(self, parent, name, rel, expect):
        cur = self.entry_in(parent, name, rel)
        if not same(cur, expect):
            raise AgentError("STALE", rel)
        return cur

    def need_root(self):
        if self.root_fd is None:
            raise AgentError("NO_ROOT", "hello first")

    # -- operations ----------------------------------------------------------
    def op_hello(self, req):
        root = req.get("root") or "~"
        home = os.path.expanduser("~")
        if root == "~" or root.startswith("~/"):
            root = os.path.join(home, root[2:]) if root != "~" else home
        elif not os.path.isabs(root):
            root = os.path.join(home, root)
        root = os.path.normpath(root)
        root_fd = directory_fd(root, req.get("create", True))
        self.op_unwatch({})
        for rel in list(self.uploads):
            self.drop_upload(rel)
        with self.root_lock:
            if self.root_fd is not None:
                os.close(self.root_fd)
            self.root_fd = root_fd
            self.root = root
        self.cache.clear()
        self.ignored = compile_ignores(req.get("ignore") or [])
        if req.get("maxFileBytes"):
            self.max_bytes = int(req["maxFileBytes"])
        return {"version": AGENT_VERSION, "root": root, "home": home}

    def walk(self, with_hash):
        entries, large, seen = {}, [], set()

        def rec(directory, dir_rel):
            for name in sorted(os.listdir(directory)):
                if "\\" in name:
                    continue
                rel = dir_rel + "/" + name if dir_rel else name
                try:
                    st = os.stat(name, dir_fd=directory, follow_symlinks=False)
                except FileNotFoundError:
                    continue
                if stat.S_ISDIR(st.st_mode):
                    if self.ignored(rel, True):
                        continue
                    try:
                        child = os.open(name, DIR_FLAGS, dir_fd=directory)
                    except OSError as error:
                        if error.errno in (errno.ENOENT, errno.ENOTDIR, errno.ELOOP):
                            continue
                        raise
                    try:
                        entries[rel] = {"t": "d"} if with_hash else ("d",)
                        rec(child, rel)
                    finally:
                        os.close(child)
                elif stat.S_ISREG(st.st_mode):
                    if self.ignored(rel, False):
                        continue
                    if st.st_size > self.max_bytes:
                        large.append({"path": rel, "size": st.st_size})
                        continue
                    if with_hash:
                        try:
                            fd = plain_file(directory, name)
                        except OSError as error:
                            if error.errno in (errno.ENOENT, errno.ENOTDIR, errno.ELOOP):
                                continue
                            raise
                        try:
                            h, st = self.hashed(rel, fd)
                        finally:
                            os.close(fd)
                        entries[rel] = {"t": "f", "s": st.st_size, "x": bool(st.st_mode & 0o100), "h": h}
                        seen.add(rel)
                    else:
                        entries[rel] = (st.st_size, st.st_mtime_ns, st.st_mode & 0o100)

        root = self.root_copy()
        try:
            rec(root, "")
        finally:
            os.close(root)
        if with_hash:
            for k in list(self.cache):
                if k not in seen:
                    del self.cache[k]
        return entries, large

    def op_scan(self, req):
        self.need_root()
        entries, large = self.walk(True)
        return {"entries": entries, "large": large}

    def op_entry(self, req):
        self.need_root()
        return {"entry": self.entry_at(req["path"])}

    def op_read(self, req):
        self.need_root()
        offset = int(req.get("offset", 0))
        with self.parent(req["path"]) as (parent, name):
            with os.fdopen(plain_file(parent, name), "rb") as f:
                if os.fstat(f.fileno()).st_size > self.max_bytes:
                    raise AgentError("TOO_LARGE", req["path"])
                f.seek(offset)
                data = f.read(max(1, min(CHUNK, int(req.get("max", CHUNK)))))
                more = len(f.read(1)) == 1
        return {"data": base64.b64encode(data).decode("ascii"), "eof": not more}

    def op_put(self, req):
        """Chunked upload: offset 0 starts a temp file, final=true commits it."""
        self.need_root()
        rel = check_rel(req["path"])
        data = base64.b64decode(req.get("data", ""))
        if int(req.get("offset", 0)) == 0:
            self.drop_upload(rel)
            with self.parent(rel, create=True) as (parent, name):
                cur = self.guard_in(parent, name, rel, req.get("expect"))
                tmp = "." + name + "." + os.urandom(8).hex() + ".owsync-tmp"
                fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o600, dir_fd=parent)
                self.uploads[rel] = {"tmp": tmp, "parent": os.dup(parent), "name": name, "fd": fd, "h": hashlib.sha256(), "cur": cur, "size": 0}
        up = self.uploads.get(rel)
        if not up:
            raise AgentError("NO_UPLOAD", rel)
        up["size"] += len(data)
        if up["size"] > self.max_bytes:
            self.drop_upload(rel)
            raise AgentError("TOO_LARGE", rel)
        view = memoryview(data)
        while view:
            count = os.write(up["fd"], view)
            view = view[count:]
        up["h"].update(data)
        if not req.get("final"):
            return {}
        try:
            if req.get("sha256") and up["h"].hexdigest() != req["sha256"]:
                raise AgentError("CORRUPT", rel)
            os.fchmod(up["fd"], 0o755 if req.get("exec") else 0o644)
            os.fsync(up["fd"])
            os.close(up["fd"])
            up["fd"] = None
            cur = up["cur"]
            self.guard_in(up["parent"], up["name"], rel, req.get("expect"))
            if cur and cur["t"] == "d":
                os.rmdir(up["name"], dir_fd=up["parent"])
            if cur is None or cur["t"] == "d":
                rename_exclusive(up["parent"], up["tmp"], up["parent"], up["name"])
            else:
                os.replace(up["tmp"], up["name"], src_dir_fd=up["parent"], dst_dir_fd=up["parent"])
            up["tmp"] = None
        finally:
            self.drop_upload(rel)
        return {}

    def drop_upload(self, rel):
        up = self.uploads.pop(rel, None)
        if not up:
            return
        if up.get("fd") is not None:
            os.close(up["fd"])
        try:
            if up.get("tmp"):
                try:
                    os.unlink(up["tmp"], dir_fd=up["parent"])
                except FileNotFoundError:
                    pass
        finally:
            os.close(up["parent"])

    def op_mkdir(self, req):
        self.need_root()
        with self.parent(req["path"], create=True) as (parent, name):
            cur = self.guard_in(parent, name, req["path"], req.get("expect"))
            if cur and cur["t"] == "d":
                return {}
            if cur:
                os.unlink(name, dir_fd=parent)
            os.mkdir(name, 0o755, dir_fd=parent)
        return {}

    def op_remove(self, req):
        self.need_root()
        rel = req["path"]
        try:
            with self.parent(rel) as (parent, name):
                cur = self.guard_in(parent, name, rel, req.get("expect"))
                if not cur:
                    return {}
                if cur["t"] == "d":
                    os.rmdir(name, dir_fd=parent)
                else:
                    os.unlink(name, dir_fd=parent)
        except OSError as e:
            if e.errno in (errno.ENOTEMPTY, errno.EEXIST):
                raise AgentError("NOT_EMPTY", rel)
            if isinstance(e, FileNotFoundError):
                if req.get("expect"):
                    raise AgentError("STALE", rel)
            else:
                raise
        self.cache.pop(rel, None)
        return {}

    def op_rename(self, req):
        self.need_root()
        with self.parent(req["path"]) as (source, name):
            self.guard_in(source, name, req["path"], req.get("expect"))
            with self.parent(req["to"]) as (destination, target):
                if self.entry_in(destination, target, req["to"]):
                    raise AgentError("EXISTS", req["to"])
                rename_exclusive(source, name, destination, target)
        self.cache.clear()
        return {}

    def op_watch(self, req):
        self.need_root()
        self.op_unwatch(req)
        interval = max(0.2, float(req.get("interval", 1.0)))
        stop = threading.Event()
        self.watch_stop = stop

        def signature():
            snap, large = self.walk(False)
            return hash((tuple(sorted(snap.items())), tuple(x["path"] for x in large)))

        # Baseline before replying, so nothing between this call and the
        # first poll can be missed (the client rescans right after).
        state = {"prev": signature()}

        def loop():
            while not stop.wait(interval):
                try:
                    sig = signature()
                except Exception:
                    continue
                if sig != state["prev"]:
                    state["prev"] = sig
                    emit({"event": "changed"})

        t = threading.Thread(target=loop, name="watch")
        t.daemon = True
        t.start()
        return {}

    def op_unwatch(self, req):
        if self.watch_stop:
            self.watch_stop.set()
            self.watch_stop = None
        return {}

    def close(self):
        self.op_unwatch({})
        for rel in list(self.uploads):
            self.drop_upload(rel)
        with self.root_lock:
            if self.root_fd is not None:
                os.close(self.root_fd)
                self.root_fd = None


def main():
    agent = Agent()
    stdin = sys.stdin.buffer
    while True:
        line = stdin.readline()
        if not line:
            break
        try:
            req = json.loads(line.decode("utf-8"))
        except ValueError:
            continue
        rid = req.get("id")
        fn = getattr(agent, "op_" + str(req.get("op")), None)
        try:
            if fn is None:
                raise AgentError("BAD_OP", str(req.get("op")))
            res = fn(req)
            res["id"] = rid
            res["ok"] = True
            emit(res)
        except AgentError as e:
            emit({"id": rid, "ok": False, "code": e.code, "error": str(e)})
        except Exception as e:  # report, keep serving
            emit({"id": rid, "ok": False, "code": "IO", "error": "%s: %s" % (type(e).__name__, e)})
    agent.close()


if __name__ == "__main__":
    main()
