# OpenWises files: op, b64(rel), b64(name), optional b64(native workspace),
# b64(native project root). Roots come only from the native opaque-id resolver.
# Directory fds and NOFOLLOW pin scope even if a pathname is replaced later.
import base64, calendar, contextlib, ctypes, errno, json, os, re, stat, sys, tarfile, time, zipfile

CHUNK = 128 * 1024
DIR_FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC

class AgentError(Exception):
    def __init__(self, code):
        self.code = code
        super().__init__(code)

def checked_absolute(path):
    return (isinstance(path, str) and path.startswith('/') and not path.startswith('//') and
            os.path.normpath(path) == path and '\\' not in path and
            all(ord(c) >= 32 and ord(c) != 127 for c in path))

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

def directory_fd(path):
    fd = os.open('/', DIR_FLAGS)
    try:
        for part in path.split('/')[1:]:
            if part:
                nxt = open_component(part, fd)
                os.close(fd)
                fd = nxt
        return fd
    except BaseException:
        os.close(fd)
        raise

def valid_name(name):
    return bool(name) and len(name.encode()) <= 255 and name not in ('.', '..') and not any(c in name for c in ('/', '\\', '\0'))

def relative_parts(path):
    if path.startswith('/') or '\\' in path or '\0' in path:
        raise AgentError('bad_path')
    parts = [p for p in path.split('/') if p not in ('', '.')]
    if '..' in parts:
        raise AgentError('bad_path')
    return parts

def metadata(fd, name):
    return os.stat(name, dir_fd=fd, follow_symlinks=False) if name else os.fstat(fd)

def open_file(fd, name):
    result = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC, dir_fd=fd)
    if not stat.S_ISREG(os.fstat(result).st_mode):
        os.close(result)
        raise AgentError('bad_path')
    return result

def rename_exclusive(parent, source, target, target_parent=None):
    # Preserve the no-overwrite contract atomically; no exists/rename race.
    target_parent = parent if target_parent is None else target_parent
    libc = ctypes.CDLL(None, use_errno=True)
    if sys.platform.startswith('linux') and hasattr(libc, 'renameat2'):
        fn, flag = libc.renameat2, 1  # RENAME_NOREPLACE
    elif sys.platform == 'darwin' and hasattr(libc, 'renameatx_np'):
        fn, flag = libc.renameatx_np, 4  # RENAME_EXCL
    else:
        raise AgentError('failed')
    fn.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
    fn.restype = ctypes.c_int
    if fn(parent, os.fsencode(source), target_parent, os.fsencode(target), flag):
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))

def remove_tree(parent, name):
    fd = os.open(name, DIR_FLAGS, dir_fd=parent)
    try:
        for child in os.listdir(fd):
            if stat.S_ISDIR(metadata(fd, child).st_mode):
                remove_tree(fd, child)
            else:
                os.unlink(child, dir_fd=fd)  # links themselves, never targets
    finally:
        os.close(fd)
    os.rmdir(name, dir_fd=parent)

LIVE = '.ow-live'

# Removed projects: ~/.openwises-trash/<name>-<UTC yyyymmdd-hhmmss>, kept 30 days.
TRASH = '.openwises-trash'
TRASH_DAYS = 30  # 0.3.40: 30 days
STAMP = re.compile(r'^(.+)-(\d{8}-\d{6})(?:\.\d+)?$')

# 0.3.41: any file or folder can go to the trash; its path (from the workspace) is kept in the
# entry name with '/' as %2F, so 撤销 puts it back where it was.
def enc_path(p):
    return p.replace('%', '%25').replace('/', '%2F')

def dec_path(n):
    return n.replace('%2F', '/').replace('%25', '%')

def to_trash(parent, leaf, path, now):
    fd = trash_fd()
    try:
        trash_items(fd, now)
        stamp = time.strftime('%Y%m%d-%H%M%S', time.gmtime(now))
        base, i = '%s-%s' % (enc_path(path), stamp), 0
        while True:
            target = base if not i else '%s.%d' % (base, i)
            if len(target.encode()) > 255:
                raise AgentError('bad_path')
            try:
                rename_exclusive(parent, leaf, target, fd)
                return target
            except FileExistsError:
                i += 1
    finally:
        os.close(fd)


# Node 1.0.28: one workspace per buyer account per node. The account directory
# (root-owned, setgid, mode 2770, group owa_<key>) is bind-mounted on every seat's
# ~/workspace, so a rename into ~/.openwises-trash would cross mounts (EXDEV) and
# a 0700 directory made by one seat would lock the account's other seats out.
# SHARED_BASE is the workspace base when it is such a directory.
SHARED_BASE = None

def shared_base(path):
    try:
        st = os.stat(path, follow_symlinks=False)
    except OSError:
        return False
    return (stat.S_ISDIR(st.st_mode) and st.st_uid == 0 and stat.S_IMODE(st.st_mode) == 0o2770
            and st.st_gid in os.getgroups())

def private_mode():
    # 0700 for a seat's own workspace; group rwx + setgid inside an account workspace.
    return 0o2770 if SHARED_BASE else 0o700

def trash_fd():
    home = SHARED_BASE or os.path.expanduser('~')
    if not checked_absolute(home):
        raise AgentError('failed')
    fd = directory_fd(home)
    try:
        try:
            os.mkdir(TRASH, 0o700, dir_fd=fd)
            if SHARED_BASE:
                t = os.open(TRASH, DIR_FLAGS, dir_fd=fd)
                try:
                    os.fchmod(t, 0o2770)
                finally:
                    os.close(t)
        except FileExistsError:
            pass
        return os.open(TRASH, DIR_FLAGS, dir_fd=fd)
    finally:
        os.close(fd)

def trash_items(fd, now):
    # Lists what can still be restored; drops entries older than TRASH_DAYS.
    rows = []
    for entry in os.listdir(fd):
        m = STAMP.match(entry)
        if not m:
            continue
        try:
            when = calendar.timegm(time.strptime(m.group(2), '%Y%m%d-%H%M%S'))
        except ValueError:
            continue
        if now - when > TRASH_DAYS * 86400:
            info = metadata(fd, entry)
            if stat.S_ISDIR(info.st_mode):
                remove_tree(fd, entry)
            else:
                os.unlink(entry, dir_fd=fd)
            continue
        rows.append({'id': entry, 'name': dec_path(m.group(1)), 'time': when})
    rows.sort(key=lambda r: -r['time'])
    return rows

def tar_directory(tar, dfd, prefix):
    # Regular files and folders only (never links), read through directory fds.
    for entry in sorted(os.listdir(dfd)):
        info = metadata(dfd, entry)
        path = prefix + entry
        if stat.S_ISDIR(info.st_mode):
            ti = tarfile.TarInfo(path)
            ti.type, ti.mode, ti.mtime = tarfile.DIRTYPE, 0o755, int(info.st_mtime)
            tar.addfile(ti)
            sub = os.open(entry, DIR_FLAGS, dir_fd=dfd)
            try:
                tar_directory(tar, sub, path + '/')
            finally:
                os.close(sub)
        elif stat.S_ISREG(info.st_mode):
            with os.fdopen(open_file(dfd, entry), 'rb') as f:
                ti = tarfile.TarInfo(path)
                ti.size, ti.mode, ti.mtime = os.fstat(f.fileno()).st_size, 0o644, int(info.st_mtime)
                tar.addfile(ti, f)

def tree_size(fd, limit=200000):
    files = size = seen = 0
    stack = [os.dup(fd)]
    try:
        while stack:
            d = stack.pop()
            try:
                for name in os.listdir(d):
                    seen += 1
                    if seen > limit:
                        return files, size, True
                    info = metadata(d, name)
                    if stat.S_ISDIR(info.st_mode):
                        stack.append(os.open(name, DIR_FLAGS, dir_fd=d))
                    elif stat.S_ISREG(info.st_mode):
                        files += 1
                        size += info.st_size
            finally:
                os.close(d)
        return files, size, False
    finally:
        for d in stack:
            os.close(d)

def copy_entry(sp, sname, dp, dname):
    info = metadata(sp, sname)
    if stat.S_ISDIR(info.st_mode):
        os.mkdir(dname, 0o755, dir_fd=dp)
        sfd, dfd = os.open(sname, DIR_FLAGS, dir_fd=sp), os.open(dname, DIR_FLAGS, dir_fd=dp)
        try:
            for c in os.listdir(sfd):
                if not stat.S_ISLNK(metadata(sfd, c).st_mode):
                    copy_entry(sfd, c, dfd, c)
        finally:
            os.close(sfd); os.close(dfd)
    elif stat.S_ISREG(info.st_mode):
        with os.fdopen(open_file(sp, sname), 'rb') as src:
            fd = os.open(dname, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o644, dir_fd=dp)
            with os.fdopen(fd, 'wb') as dst:
                copy_stream(src, dst)

def copy_stream(source, destination):
    while True:
        block = source.read(CHUNK)
        if not block:
            return
        destination.write(block)

def zip_directory(archive, directory, prefix=''):
    for name in sorted(os.listdir(directory)):
        info = metadata(directory, name)
        member = prefix + name
        if stat.S_ISDIR(info.st_mode):
            child = os.open(name, DIR_FLAGS, dir_fd=directory)
            try:
                zip_directory(archive, child, member + '/')
            finally:
                os.close(child)
        elif stat.S_ISREG(info.st_mode):
            with os.fdopen(open_file(directory, name), 'rb') as source:
                info = os.fstat(source.fileno())
                date = time.localtime(info.st_mtime)[:6]
                if not 1980 <= date[0] <= 2107:
                    date = (1980, 1, 1, 0, 0, 0)
                item = zipfile.ZipInfo(member, date)
                item.compress_type = zipfile.ZIP_DEFLATED
                item.external_attr = info.st_mode << 16
                with archive.open(item, 'w', force_zip64=True) as destination:
                    copy_stream(source, destination)

class Workspace:
    def __init__(self, base, root):
        if (not checked_absolute(base) or not checked_absolute(root) or
                not (root == base or root.startswith(base.rstrip('/') + '/'))):
            raise AgentError('bad_path')
        base_fd = directory_fd(base)
        self.fd = None
        self.base = base
        try:
            fd = os.dup(base_fd)
            try:
                for part in root[len(base):].lstrip('/').split('/'):
                    if part:
                        nxt = os.open(part, DIR_FLAGS, dir_fd=fd)
                        os.close(fd)
                        fd = nxt
                self.fd = fd
            except BaseException:
                os.close(fd)
                raise
        finally:
            os.close(base_fd)
        self.root = root

    def close(self):
        if self.fd is not None:
            os.close(self.fd)
            self.fd = None

    @contextlib.contextmanager
    def parent(self, path):
        parts = relative_parts(path)
        fd = os.dup(self.fd)
        try:
            for part in parts[:-1]:
                nxt = os.open(part, DIR_FLAGS, dir_fd=fd)
                os.close(fd)
                fd = nxt
            name = parts[-1] if parts else ''
            info = metadata(fd, name)
            if stat.S_ISLNK(info.st_mode):
                raise AgentError('bad_path')
            yield fd, name, '/'.join(parts), info
        finally:
            os.close(fd)

    def handle(self, op, rel, name, source, out):
        if op == 'probe':
            if rel or name:
                raise AgentError('bad_path')
            # Native VS Code preflight: constructor already opened both roots
            # without following links. Never return a directory listing here.
            out.write(b'{"ok": true}')
            out.flush()
            return
        if op in ('del', 'plan', 'mv2', 'cp2'):
            self.file_op(op, rel, name, out)
            out.flush()
            return
        if op in ('livedir', 'livepurge'):
            self.live_op(op, rel, name, out)
            out.flush()
            return
        if op in ('du', 'trash', 'trashls', 'restore', 'trashget', 'trashdrop'):
            self.trash_op(op, rel, name, out)
            out.flush()
            return
        with self.parent(rel) as (parent, leaf, clean, info):
            if op in ('list', 'put', 'mkdir'):
                directory = os.open(leaf, DIR_FLAGS, dir_fd=parent) if leaf else os.dup(parent)
                try:
                    if op == 'list':
                        rows = []
                        for entry in os.scandir(directory):
                            item = metadata(directory, entry.name)
                            if stat.S_ISDIR(item.st_mode) or stat.S_ISREG(item.st_mode):
                                rows.append({'name': entry.name, 'dir': stat.S_ISDIR(item.st_mode), 'size': item.st_size, 'mtime': int(item.st_mtime)})
                        rows.sort(key=lambda r: (not r['dir'], r['name'].lower()))
                        out.write(json.dumps({'path': clean, 'entries': rows[:5000]}).encode())
                    else:
                        if not valid_name(name):
                            raise AgentError('bad_path')
                        if op == 'mkdir':
                            os.mkdir(name, 0o755, dir_fd=directory)
                            final = name
                        else:
                            base, ext = os.path.splitext(name)
                            final, index = name, 0
                            while True:
                                try:
                                    fd = os.open(final, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC, 0o644, dir_fd=directory)
                                    break
                                except FileExistsError:
                                    index += 1
                                    final = '%s (%d)%s' % (base, index, ext)
                            with os.fdopen(fd, 'wb') as destination:
                                copy_stream(source, destination)
                        out.write(json.dumps({'name': final}).encode())
                finally:
                    os.close(directory)
            elif op == 'get':
                if stat.S_ISDIR(info.st_mode):
                    directory = os.open(leaf, DIR_FLAGS, dir_fd=parent) if leaf else os.dup(parent)
                    try:
                        archive_name = (leaf or os.path.basename(self.root) or 'workspace') + '.zip'
                        out.write((json.dumps({'kind': 'zip', 'name': archive_name}) + '\n').encode())
                        out.flush()
                        with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED) as archive:
                            zip_directory(archive, directory)
                    finally:
                        os.close(directory)
                elif stat.S_ISREG(info.st_mode) and leaf:
                    with os.fdopen(open_file(parent, leaf), 'rb') as source_file:
                        out.write((json.dumps({'kind': 'file', 'name': leaf, 'size': os.fstat(source_file.fileno()).st_size}) + '\n').encode())
                        copy_stream(source_file, out)
                else:
                    raise AgentError('not_found')
            elif op == 'rm':
                if not clean:
                    raise AgentError('bad_path')
                if stat.S_ISDIR(info.st_mode):
                    remove_tree(parent, leaf)
                elif stat.S_ISREG(info.st_mode):
                    os.unlink(leaf, dir_fd=parent)
                else:
                    raise AgentError('not_found')
                out.write(b'{"ok": true}')
            elif op == 'mv':
                if not clean or not valid_name(name):
                    raise AgentError('bad_path')
                rename_exclusive(parent, leaf, name)
                out.write(json.dumps({'name': name}).encode())
            else:
                raise AgentError('bad_op')
        out.flush()

    def open_dir(self, rel):
        fd = os.dup(self.fd)
        try:
            for part in relative_parts(rel):
                nxt = os.open(part, DIR_FLAGS, dir_fd=fd)
                os.close(fd)
                fd = nxt
            return fd
        except BaseException:
            os.close(fd)
            raise

    def from_base(self, rel):
        pre = self.root[len(self.base):].strip('/')
        return '/'.join(([pre] if pre else []) + relative_parts(rel))

    # 0.3.41: delete = to the trash (30 days); move / copy into a folder; a folder onto a folder
    # of the same name merges; a clash is answered once per batch: overwrite (the old one goes to the
    # trash), both (a numbered name) or skip.
    def file_op(self, op, rel, name, out):
        parts = relative_parts(rel)
        if not parts:
            raise AgentError('bad_path')
        now = int(time.time())
        if op == 'del':
            with self.parent(rel) as (parent, leaf, clean, info):
                target = to_trash(parent, leaf, self.from_base(clean), now)
            out.write(json.dumps({'id': target, 'name': self.from_base(clean), 'time': now}).encode())
            return
        try:
            arg = json.loads(name or '{}')
        except ValueError:
            raise AgentError('bad_path')
        to, mode = str(arg.get('to', '')), str(arg.get('mode', 'ask'))
        dest_parts = relative_parts(to)
        if dest_parts[:len(parts)] == parts:
            raise AgentError('into_itself')
        dest = self.open_dir(to)
        try:
            with self.parent(rel) as (parent, leaf, clean, info):
                if op == 'plan':
                    out.write(json.dumps({'clashes': self.clashes(parent, leaf, dest, leaf)}).encode())
                    return
                same = dest_parts == parts[:-1]
                if same and op == 'mv2':
                    out.write(b'{"ok": true}')
                    return
                self.transfer(parent, leaf, dest, leaf, '/'.join(dest_parts + [leaf]), 'both' if same else mode, op == 'mv2', now)
        finally:
            os.close(dest)
        out.write(b'{"ok": true}')

    def clashes(self, sp, sname, dp, dname):
        st = metadata(sp, sname)
        try:
            dt = metadata(dp, dname)
        except FileNotFoundError:
            return 0
        if stat.S_ISDIR(st.st_mode) and stat.S_ISDIR(dt.st_mode):
            sfd, dfd = os.open(sname, DIR_FLAGS, dir_fd=sp), os.open(dname, DIR_FLAGS, dir_fd=dp)
            try:
                return sum(self.clashes(sfd, c, dfd, c) for c in os.listdir(sfd))
            finally:
                os.close(sfd); os.close(dfd)
        return 1

    def transfer(self, sp, sname, dp, dname, drel, mode, move, now):
        st = metadata(sp, sname)
        if stat.S_ISLNK(st.st_mode):
            return
        try:
            dt = metadata(dp, dname)
        except FileNotFoundError:
            dt = None
        if dt is not None and stat.S_ISDIR(st.st_mode) and stat.S_ISDIR(dt.st_mode):
            sfd, dfd = os.open(sname, DIR_FLAGS, dir_fd=sp), os.open(dname, DIR_FLAGS, dir_fd=dp)
            try:
                for c in os.listdir(sfd):
                    self.transfer(sfd, c, dfd, c, drel + '/' + c, mode, move, now)
            finally:
                os.close(sfd); os.close(dfd)
            if move:
                try:
                    os.rmdir(sname, dir_fd=sp)
                except OSError:
                    pass  # skipped items stay where they were
            return
        if dt is not None:
            if mode == 'skip':
                return
            if mode == 'overwrite':
                to_trash(dp, dname, self.from_base(drel), now)
            elif mode == 'both':
                base, ext = os.path.splitext(dname) if not stat.S_ISDIR(st.st_mode) else (dname, '')
                i = 1
                while True:
                    cand = '%s (%d)%s' % (base, i, ext)
                    try:
                        metadata(dp, cand)
                        i += 1
                    except FileNotFoundError:
                        break
                dname = cand
            else:
                raise AgentError('conflict')
        if move:
            rename_exclusive(sp, sname, dname, dp)
        else:
            copy_entry(sp, sname, dp, dname)

    # 0.3.45 (local-first folders): the node's temporary working copy of a folder that stays on the
    # user's computer: <workspace>/.ow-live/<folder id>/<name>, every level 0700 (the seat user only).
    # livedir empties and recreates it for a new conversation; livepurge deletes it for good (no
    # trash, no 30 days): the authoritative copy is on the user's computer.
    def live_op(self, op, rel, name, out):
        if not valid_name(rel) or len(rel) > 64 or not all(c.isalnum() or c == '-' for c in rel):
            raise AgentError('bad_path')
        if op == 'livedir' and not valid_name(name):
            raise AgentError('bad_path')
        if op == 'livepurge' and name:
            raise AgentError('bad_path')
        mode = private_mode()
        try:
            os.mkdir(LIVE, 0o700, dir_fd=self.fd)
        except FileExistsError:
            pass
        if not stat.S_ISDIR(metadata(self.fd, LIVE).st_mode):
            raise AgentError('bad_path')
        live = os.open(LIVE, DIR_FLAGS, dir_fd=self.fd)
        try:
            # In an account workspace another seat of the same account may own it.
            if os.fstat(live).st_uid == os.geteuid():
                os.fchmod(live, mode)
            try:
                info = metadata(live, rel)
            except FileNotFoundError:
                info = None
            if info is not None:
                if stat.S_ISDIR(info.st_mode):
                    remove_tree(live, rel)
                else:
                    os.unlink(rel, dir_fd=live)
            if op == 'livedir':
                os.mkdir(rel, 0o700, dir_fd=live)
                d = os.open(rel, DIR_FLAGS, dir_fd=live)
                try:
                    os.fchmod(d, mode)
                    os.mkdir(name, 0o700, dir_fd=d)
                    if mode != 0o700:
                        n = os.open(name, DIR_FLAGS, dir_fd=d)
                        try:
                            os.fchmod(n, mode)
                        finally:
                            os.close(n)
                finally:
                    os.close(d)
        finally:
            os.close(live)
        out.write(json.dumps({'ok': True}).encode())

    def trash_op(self, op, rel, name, out):
        # Only top-level project folders of the workspace, never the workspace itself.
        now = int(time.time())
        if op == 'trashls':
            fd = trash_fd()
            try:
                out.write(json.dumps({'items': trash_items(fd, now)}).encode())
            finally:
                os.close(fd)
            return
        if op in ('trashget', 'trashdrop'):
            # 0.3.51: an item deleted in a local-first folder is restored into the LOCAL
            # folder: Desktop reads it from the trash (a file, or a folder as tar), then drops the entry.
            if rel or not valid_name(name or '') or not STAMP.match(name or ''):
                raise AgentError('bad_path')
            fd = trash_fd()
            try:
                info = metadata(fd, name)
                if op == 'trashdrop':
                    if stat.S_ISDIR(info.st_mode):
                        remove_tree(fd, name)
                    else:
                        os.unlink(name, dir_fd=fd)
                    out.write(json.dumps({'ok': True}).encode())
                elif stat.S_ISREG(info.st_mode):
                    with os.fdopen(open_file(fd, name), 'rb') as src:
                        out.write((json.dumps({'kind': 'file', 'size': os.fstat(src.fileno()).st_size}) + '\n').encode())
                        out.flush()
                        copy_stream(src, out)
                elif stat.S_ISDIR(info.st_mode):
                    out.write((json.dumps({'kind': 'tar'}) + '\n').encode())
                    out.flush()
                    d = os.open(name, DIR_FLAGS, dir_fd=fd)
                    try:
                        with tarfile.open(fileobj=out, mode='w|') as tar:
                            tar_directory(tar, d, '')
                    finally:
                        os.close(d)
                else:
                    raise AgentError('not_found')
            finally:
                os.close(fd)
            return
        if op == 'restore':
            m = STAMP.match(name or '')
            if rel or not valid_name(name or '') or not m:
                raise AgentError('bad_path')
            fd = trash_fd()
            original = dec_path(m.group(1))
            parts = relative_parts(original)
            if not parts:
                raise AgentError('bad_path')
            target = os.dup(self.fd)
            try:
                metadata(fd, name)
                for part in parts[:-1]:
                    try:
                        os.mkdir(part, 0o755, dir_fd=target)
                    except FileExistsError:
                        pass
                    nxt = os.open(part, DIR_FLAGS, dir_fd=target)
                    os.close(target)
                    target = nxt
                rename_exclusive(fd, name, parts[-1], target)
            finally:
                os.close(fd)
                os.close(target)
            out.write(json.dumps({'name': original}).encode())
            return
        if not valid_name(rel) or name:
            raise AgentError('bad_path')
        info = metadata(self.fd, rel)
        if not stat.S_ISDIR(info.st_mode):
            raise AgentError('not_found')
        if op == 'du':
            d = os.open(rel, DIR_FLAGS, dir_fd=self.fd)
            try:
                files, size, capped = tree_size(d)
            finally:
                os.close(d)
            out.write(json.dumps({'files': files, 'bytes': size, 'capped': capped}).encode())
            return
        fd = trash_fd()
        try:
            trash_items(fd, now)
            stamp = time.strftime('%Y%m%d-%H%M%S', time.gmtime(now))
            target = '%s-%s' % (rel, stamp)
            if len(target.encode()) > 255:
                raise AgentError('bad_path')
            rename_exclusive(self.fd, rel, target, fd)
        finally:
            os.close(fd)
        out.write(json.dumps({'id': target, 'name': rel, 'time': now}).encode())

def argument(argv, index):
    try:
        return base64.b64decode(argv[index], validate=True).decode('utf-8') if len(argv) > index else ''
    except (ValueError, UnicodeError):
        raise AgentError('bad_path')

def main(argv):
    global SHARED_BASE
    base = argument(argv, 4) or os.path.normpath(os.path.expanduser('~/workspace'))
    root = argument(argv, 5) or base
    if shared_base(base):
        SHARED_BASE = base
    workspace = None
    try:
        try:
            workspace = Workspace(base, root)
        except FileNotFoundError:
            raise AgentError('no_workspace')
        workspace.handle(argv[1] if len(argv) > 1 else '', argument(argv, 2), argument(argv, 3), sys.stdin.buffer, sys.stdout.buffer)
    finally:
        if workspace is not None:
            workspace.close()

if __name__ == '__main__':
    try:
        main(sys.argv)
    except (AgentError, OSError) as error:
        code = error.code if isinstance(error, AgentError) else {errno.ENOENT: 'not_found', errno.EEXIST: 'exists', errno.ELOOP: 'bad_path', errno.ENOTDIR: 'bad_path'}.get(error.errno, 'failed')
        sys.stderr.write('openwises:error:' + code + '\n')
        sys.exit(3)
