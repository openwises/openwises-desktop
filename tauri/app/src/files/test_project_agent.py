"""Real temporary filesystem/exec coverage; no network or personal files."""
import base64
import concurrent.futures
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import zipfile

HERE = Path(__file__).resolve().parent
AGENT = HERE / "agent.py"
GUARD = HERE.parents[2] / "crates/ow-core/src/project_guard.py"
spec = importlib.util.spec_from_file_location("project_files_agent", AGENT)
agent = importlib.util.module_from_spec(spec)
spec.loader.exec_module(agent)


def b64(value):
    return base64.b64encode(str(value).encode()).decode()


class ProjectAgentTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="ow-project-scope-")
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name).resolve()
        self.base = self.home / "workspace"
        self.project = self.base / "项目 space #1"
        self.project.mkdir(parents=True)
        self.sibling = self.base / "other-project"
        self.sibling.mkdir()
        self.outside = self.home / "outside"
        self.outside.mkdir()
        (self.project / "a.txt").write_bytes(b"original")
        (self.sibling / "private.txt").write_bytes(b"SIBLING")
        (self.outside / "secret.txt").write_bytes(b"OUTSIDE")

    def invoke(self, op, rel="", name="", data=b"", root=None, base=None, legacy=False):
        args = [sys.executable, str(AGENT), op, b64(rel), b64(name)]
        if not legacy:
            args += [b64(base or self.base), b64(root or self.project)]
        env = dict(os.environ, HOME=str(self.home))
        return subprocess.run(args, input=data, capture_output=True, env=env, timeout=10)

    def workspace(self):
        workspace = agent.Workspace(str(self.base), str(self.project))
        self.addCleanup(workspace.close)
        return workspace

    def test_legacy_root_and_project_contracts(self):
        old = self.invoke("list", legacy=True)
        self.assertEqual(old.returncode, 0, old.stderr)
        self.assertEqual({e["name"] for e in json.loads(old.stdout)["entries"]}, {"项目 space #1", "other-project"})
        result = self.invoke("list")
        self.assertEqual(json.loads(result.stdout)["entries"][0]["name"], "a.txt")
        put = self.invoke("put", name="a.txt", data=b"new")
        self.assertEqual(json.loads(put.stdout), {"name": "a (1).txt"})
        self.assertEqual((self.project / "a.txt").read_bytes(), b"original")
        result = self.invoke("get", "a (1).txt")
        header, body = result.stdout.split(b"\n", 1)
        self.assertEqual(json.loads(header), {"kind": "file", "name": "a (1).txt", "size": 3})
        self.assertEqual(body, b"new")
        self.assertEqual(self.invoke("mkdir", name="folder").returncode, 0)
        self.assertEqual(self.invoke("mv", "folder", "renamed").returncode, 0)
        self.assertEqual(self.invoke("rm", "renamed").returncode, 0)

    def test_probe_checks_only_the_native_root_and_returns_no_listing(self):
        result = self.invoke("probe")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), {"ok": True})
        self.assertNotIn(b"a.txt", result.stdout)
        for rel, name in [("a.txt", ""), ("", "a.txt"), (".", ""), ("../other-project", "")]:
            rejected = self.invoke("probe", rel, name)
            self.assertEqual(rejected.returncode, 3)
            self.assertEqual(rejected.stdout, b"")
        for root in [self.outside, self.project / "missing"]:
            rejected = self.invoke("probe", root=root)
            self.assertEqual(rejected.returncode, 3)
            self.assertEqual(rejected.stdout, b"")
        linked = self.base / "probe-link"
        linked.symlink_to(self.project, target_is_directory=True)
        rejected = self.invoke("probe", root=linked)
        self.assertEqual(rejected.returncode, 3)
        self.assertEqual(rejected.stdout, b"")

    def test_outside_sibling_and_noncanonical_roots_are_refused(self):
        roots = [self.outside, str(self.base) + "/../outside", str(self.base) + "//项目 space #1", str(self.project) + "/."]
        for root in roots:
            result = self.invoke("list", root=root)
            self.assertEqual(result.returncode, 3, root)
            self.assertNotIn(b"OUTSIDE", result.stdout)
            self.assertIn(b"openwises:error:bad_path", result.stderr)
        for op, rel, name in [("get", "../other-project/private.txt", ""), ("get", "/etc/passwd", ""), ("rm", "", ""), ("mv", "", "x"), ("put", "", "../escape"), ("mkdir", "", "a/b")]:
            result = self.invoke(op, rel, name, b"data")
            self.assertEqual(result.returncode, 3, (op, rel, name))
        self.assertEqual((self.sibling / "private.txt").read_bytes(), b"SIBLING")

    def test_symlink_roots_ancestors_leaves_and_upload_dirs_are_refused(self):
        link = self.base / "linked"
        link.symlink_to(self.outside, target_is_directory=True)
        self.assertEqual(self.invoke("list", root=link).returncode, 3)
        ancestor = self.home / "alias"
        ancestor.symlink_to(self.base, target_is_directory=True)
        self.assertEqual(self.invoke("list", base=ancestor, root=ancestor / self.project.name).returncode, 3)
        (self.project / "linked").symlink_to(self.outside, target_is_directory=True)
        (self.project / "peek.txt").symlink_to(self.outside / "secret.txt")
        for op, rel, name in [("get", "peek.txt", ""), ("get", "linked/secret.txt", ""), ("put", "linked", "new.txt"), ("mkdir", "linked", "new"), ("rm", "peek.txt", "")]:
            result = self.invoke(op, rel, name, b"never outside")
            self.assertEqual(result.returncode, 3, (op, rel))
            self.assertNotIn(b"OUTSIDE", result.stdout)
        self.assertFalse((self.outside / "new.txt").exists())
        self.assertEqual((self.outside / "secret.txt").read_bytes(), b"OUTSIDE")

    def test_open_root_fd_survives_path_replacement_without_following_new_link(self):
        workspace = self.workspace()
        original = self.base / "pinned-original"
        self.project.rename(original)
        self.project.symlink_to(self.outside, target_is_directory=True)
        output = io.BytesIO()
        workspace.handle("get", "a.txt", "", io.BytesIO(), output)
        self.assertTrue(output.getvalue().endswith(b"\noriginal"))
        workspace.handle("put", "", "new.txt", io.BytesIO(b"inside pinned root"), io.BytesIO())
        self.assertEqual((original / "new.txt").read_bytes(), b"inside pinned root")
        self.assertFalse((self.outside / "new.txt").exists())
        self.assertEqual(self.invoke("get", "secret.txt").returncode, 3)

    def test_open_ancestor_fd_and_leaf_swap_do_not_read_external_sentinel(self):
        workspace = self.workspace()
        directory = self.project / "dir"
        directory.mkdir()
        (directory / "a.txt").write_bytes(b"pinned child")
        with workspace.parent("dir/a.txt") as (parent, leaf, _, _):
            directory.rename(self.project / "old-dir")
            directory.symlink_to(self.outside, target_is_directory=True)
            with os.fdopen(agent.open_file(parent, leaf), "rb") as source:
                self.assertEqual(source.read(), b"pinned child")
        with workspace.parent("a.txt") as (parent, leaf, _, _):
            (self.project / "a.txt").unlink()
            (self.project / "a.txt").symlink_to(self.outside / "secret.txt")
            with self.assertRaises((OSError, agent.AgentError)):
                agent.open_file(parent, leaf)

    def test_zip_is_streamed_skips_links_and_recursive_remove_preserves_targets(self):
        directory = self.project / "tree"
        directory.mkdir()
        body = os.urandom(3 * 1024 * 1024)
        (directory / "large.bin").write_bytes(body)
        (directory / "peek").symlink_to(self.outside, target_is_directory=True)
        class Sink:
            def __init__(self):
                self.buffer = io.BytesIO()
                self.maximum = 0
            def write(self, data):
                self.maximum = max(self.maximum, len(data))
                if len(data) > 2 * agent.CHUNK:
                    raise AssertionError("file body was buffered in full")
                return self.buffer.write(data)
            def flush(self):
                pass
        sink = Sink()
        self.workspace().handle("get", "tree", "", io.BytesIO(), sink)
        header, content = sink.buffer.getvalue().split(b"\n", 1)
        self.assertEqual(json.loads(header), {"kind": "zip", "name": "tree.zip"})
        with zipfile.ZipFile(io.BytesIO(content)) as archive:
            self.assertEqual(archive.namelist(), ["large.bin"])
            self.assertEqual(archive.read("large.bin"), body)
        self.assertLessEqual(sink.maximum, 2 * agent.CHUNK)
        self.assertEqual(self.invoke("rm", "tree").returncode, 0)
        self.assertEqual((self.outside / "secret.txt").read_bytes(), b"OUTSIDE")

    def test_concurrent_put_and_rename_never_overwrite_existing_or_each_other(self):
        workspace = self.workspace()
        def put(value):
            output = io.BytesIO()
            workspace.handle("put", "", "a.txt", io.BytesIO(value), output)
            return json.loads(output.getvalue())["name"]
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            names = list(pool.map(put, [b"first", b"second"]))
        self.assertEqual(set(names), {"a (1).txt", "a (2).txt"})
        self.assertEqual((self.project / "a.txt").read_bytes(), b"original")
        (self.project / "left").write_bytes(b"left")
        (self.project / "right").write_bytes(b"right")
        def rename(name):
            try:
                workspace.handle("mv", name, "winner", io.BytesIO(), io.BytesIO())
                return True
            except FileExistsError:
                return False
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            wins = list(pool.map(rename, ["left", "right"]))
        self.assertEqual(sum(wins), 1)
        self.assertIn((self.project / "winner").read_bytes(), [b"left", b"right"])
        self.assertEqual((self.project / "left").exists() + (self.project / "right").exists(), 1)

    def test_guard_executes_fixed_cli_in_unicode_project_after_login_environment(self):
        tools = self.home / "bin"
        tools.mkdir()
        program = "#!" + sys.executable + "\nimport json,os,sys\nprint(json.dumps({'cwd':os.getcwd(),'args':sys.argv[1:]}))\n"
        for name in ["codex", "claude", "test-shell"]:
            item = tools / name
            item.write_text(program)
            item.chmod(0o700)
        env = dict(os.environ, PATH=str(tools) + os.pathsep + os.environ.get("PATH", ""), SHELL=str(tools / "test-shell"))
        for kind, model in [("codex", "codex/gpt-6.1-sol"), ("claude", "claude/claude-sonnet-4-5"), ("shell", "")]:
            result = subprocess.run([sys.executable, str(GUARD), str(self.base), str(self.project), kind, model], capture_output=True, env=env, timeout=5)
            self.assertEqual(result.returncode, 0, result.stderr)
            value = json.loads(result.stdout)
            self.assertEqual(value["cwd"], str(self.project))
            self.assertEqual(value["args"], ["--model", model] if model else [])
        for kind, model, target in [("other", "", self.project), ("codex", "claude/x", self.project), ("claude", "$(touch bad)", self.project), ("shell", "gpt-5", self.project), ("codex", "", self.outside), ("codex", "", self.project / "missing")]:
            result = subprocess.run([sys.executable, str(GUARD), str(self.base), str(target), kind, model], capture_output=True, env=env, timeout=5)
            self.assertNotEqual(result.returncode, 0, (kind, model, target))
            self.assertEqual(result.stdout, b"")
        linked = self.base / "symlink"
        linked.symlink_to(self.project, target_is_directory=True)
        result = subprocess.run([sys.executable, str(GUARD), str(self.base), str(linked), "codex", ""], capture_output=True, env=env, timeout=5)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, b"")


class ProjectTrashTest(unittest.TestCase):
    """Removing a project with its cloud folder: ~/.openwises-trash, 30 days, undo."""
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="ow-trash-")
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name).resolve()
        self.base = self.home / "workspace"
        (self.base / "proj" / "src").mkdir(parents=True)
        (self.base / "proj" / "src" / "a.txt").write_bytes(b"12345")
        (self.base / "proj" / "b.txt").write_bytes(b"xy")
        self.trash = self.home / ".openwises-trash"

    def run_op(self, op, rel="", name=""):
        args = [sys.executable, str(AGENT), op, b64(rel), b64(name), b64(self.base), b64(self.base)]
        r = subprocess.run(args, capture_output=True, env=dict(os.environ, HOME=str(self.home)), timeout=10)
        return r.returncode, (json.loads(r.stdout) if r.returncode == 0 else r.stderr.decode())

    def test_du_counts_files_and_bytes(self):
        code, v = self.run_op("du", "proj")
        self.assertEqual(code, 0, v)
        self.assertEqual((v["files"], v["bytes"], v["capped"]), (2, 7, False))

    def test_trash_then_list_then_restore(self):
        code, v = self.run_op("trash", "proj")
        self.assertEqual(code, 0, v)
        self.assertFalse((self.base / "proj").exists())
        self.assertTrue((self.trash / v["id"] / "src" / "a.txt").is_file())
        self.assertEqual(oct(self.trash.stat().st_mode & 0o777), "0o700")
        code, items = self.run_op("trashls")
        self.assertEqual([i["name"] for i in items["items"]], ["proj"])
        code, r = self.run_op("restore", "", v["id"])
        self.assertEqual(code, 0, r)
        self.assertEqual((self.base / "proj" / "b.txt").read_bytes(), b"xy")
        self.assertEqual(self.run_op("trashls")[1]["items"], [])

    def test_restore_never_overwrites_a_new_folder(self):
        code, v = self.run_op("trash", "proj")
        (self.base / "proj").mkdir()
        code, err = self.run_op("restore", "", v["id"])
        self.assertNotEqual(code, 0)
        self.assertIn("openwises:error:exists", err)
        self.assertTrue((self.trash / v["id"]).is_dir())

    def test_entries_older_than_seven_days_are_purged(self):
        self.trash.mkdir(mode=0o700)
        (self.trash / "old-20200101-000000" / "x").mkdir(parents=True)
        (self.trash / "keep-me-not-a-stamp").mkdir()
        code, items = self.run_op("trashls")
        self.assertEqual(items["items"], [])
        self.assertFalse((self.trash / "old-20200101-000000").exists())
        self.assertTrue((self.trash / "keep-me-not-a-stamp").exists())

    def test_refuses_workspace_root_nested_paths_files_and_links(self):
        (self.base / "link").symlink_to(self.base / "proj", target_is_directory=True)
        (self.base / "file.txt").write_bytes(b"f")
        for rel in ["", ".", "..", "proj/src", "link", "file.txt", "missing"]:
            code, err = self.run_op("trash", rel)
            self.assertNotEqual(code, 0, rel)
        self.assertTrue((self.base / "proj" / "src" / "a.txt").is_file())
        self.assertTrue((self.base / "link").is_symlink())
        for name in ["", "../x", "proj", "a/b-20261121-000000"]:
            self.assertNotEqual(self.run_op("restore", "", name)[0], 0, name)


if __name__ == "__main__":
    unittest.main()
