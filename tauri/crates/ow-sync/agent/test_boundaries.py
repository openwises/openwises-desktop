"""Real temporary filesystem gates for the unchanged sync protocol shape."""
import base64
import hashlib
import importlib.util
import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("sync_agent", Path(__file__).with_name("agent.py"))
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class Boundaries(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.base = Path(self.temp.name).resolve()
        self.root = self.base / "project 空格"
        self.outside = self.base / "outside"
        (self.root / "nested").mkdir(parents=True)
        self.outside.mkdir()
        (self.root / "sentinel").write_bytes(b"inside")
        (self.outside / "sentinel").write_bytes(b"PRIVATE")
        self.agent = module.Agent()
        self.agent.op_hello({"root": str(self.root)})

    def tearDown(self):
        self.agent.close()
        self.temp.cleanup()

    def put(self, path, data, **extra):
        return self.agent.op_put(dict(path=path, data=base64.b64encode(data).decode(), final=True,
                                      sha256=hashlib.sha256(data).hexdigest(), **extra))

    def test_root_is_pinned_after_path_replacement(self):
        retained = self.base / "retained"
        self.root.rename(retained)
        self.root.symlink_to(self.outside)
        result = self.agent.op_read({"path": "sentinel"})
        self.assertEqual(base64.b64decode(result["data"]), b"inside")
        self.put("new.txt", b"inside only")
        self.assertEqual((retained / "new.txt").read_bytes(), b"inside only")
        self.assertFalse((self.outside / "new.txt").exists())
        self.assertEqual((self.outside / "sentinel").read_bytes(), b"PRIVATE")

    def test_parent_and_leaf_links_cannot_escape(self):
        (self.root / "nested").rename(self.root / "retained")
        (self.root / "nested").symlink_to(self.outside)
        (self.root / "link").symlink_to(self.outside / "sentinel")
        for rel in ["nested/sentinel", "link", "../outside/sentinel", "/etc/passwd"]:
            with self.assertRaises((OSError, module.AgentError)):
                self.agent.op_read({"path": rel})
        for action in [lambda: self.put("nested/new", b"never"),
                       lambda: self.agent.op_mkdir({"path": "nested/new"}),
                       lambda: self.agent.op_remove({"path": "nested/sentinel", "expect": {"t": "f"}}),
                       lambda: self.agent.op_rename({"path": "sentinel", "to": "nested/new", "expect": self.agent.entry_at("sentinel")})]:
            with self.assertRaises((OSError, module.AgentError)):
                action()
        self.assertEqual((self.outside / "sentinel").read_bytes(), b"PRIVATE")
        self.assertFalse((self.outside / "new").exists())
        self.assertNotIn("nested/sentinel", self.agent.op_scan({})["entries"])

    def test_inflight_upload_keeps_its_open_parent(self):
        data = b"first second"
        self.agent.op_put({"path": "nested/image", "data": base64.b64encode(b"first ").decode(), "offset": 0, "final": False})
        (self.root / "nested").rename(self.root / "retained")
        (self.root / "nested").symlink_to(self.outside)
        self.agent.op_put({"path": "nested/image", "data": base64.b64encode(b"second").decode(), "offset": 6,
                           "final": True, "sha256": hashlib.sha256(data).hexdigest()})
        self.assertEqual((self.root / "retained/image").read_bytes(), data)
        self.assertFalse((self.outside / "image").exists())

    def test_guards_and_no_replace_contract_remain(self):
        before = self.agent.entry_at("sentinel")
        (self.root / "sentinel").write_bytes(b"edited after scan")
        with self.assertRaises(module.AgentError):
            self.put("sentinel", b"would overwrite", expect=before)
        self.assertEqual((self.root / "sentinel").read_bytes(), b"edited after scan")
        self.put("new", b"preserve")
        with self.assertRaises(module.AgentError):
            self.agent.op_rename({"path": "sentinel", "to": "new", "expect": self.agent.entry_at("sentinel")})
        self.assertEqual((self.root / "new").read_bytes(), b"preserve")
        one = self.agent.op_scan({})["entries"]
        self.assertEqual(one, self.agent.op_scan({})["entries"])

    def test_hello_refuses_a_symlink_root_and_ancestor(self):
        other = module.Agent()
        try:
            (self.base / "link-root").symlink_to(self.outside)
            for root in [self.base / "link-root", self.base / "link-root/sub"]:
                with self.assertRaises(OSError):
                    other.op_hello({"root": str(root)})
            self.assertFalse((self.outside / "sub").exists())
        finally:
            other.close()


if __name__ == "__main__":
    unittest.main()
