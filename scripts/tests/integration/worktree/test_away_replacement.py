"""`away merge` finds a replacement test in any language, over a real git repo."""
import subprocess
import tempfile
import unittest
from pathlib import Path

from integracion import integracion
from worktree_fixture import lento
from worktree import away

FILES = {"tests/t.py": "class T:\n    def test_new(self): pass\n",
         "crates/x/tests/w.rs": "#[test]\nfn verdict_is_merged() {}\n",
         "web/a.test.ts": "it('keeps_the_line', () => {})\n"}


@integracion
@lento('git init and commit in a temp repo, once per class')
class AwayReplacementTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls._tmp = tempfile.TemporaryDirectory()
        cls.repo = Path(cls._tmp.name)
        for rel, text in FILES.items():
            (cls.repo / rel).parent.mkdir(parents=True, exist_ok=True)
            (cls.repo / rel).write_text(text)
        for args in (["init", "-q"], ["add", "-A"], ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"]):
            subprocess.run(["git", *args], cwd=cls.repo, check=True)

    @classmethod
    def tearDownClass(cls):
        cls._tmp.cleanup()

    def test_a_replacement_in_any_language_is_found_at_head(self):
        for ref in ("tests/t.py::T.test_new", "crates/x/tests/w.rs::verdict_is_merged",
                    "crates/x/tests/w.rs::w::verdict_is_merged", "web/a.test.ts::keeps_the_line"):
            self.assertTrue(away.defined_at(str(self.repo), "HEAD", ref), ref)
        for ref in ("tests/t.py::T.test_gone", "crates/x/tests/w.rs::verdict", "web/b.test.ts::keeps_the_line", "::x"):
            self.assertFalse(away.defined_at(str(self.repo), "HEAD", ref), ref)


if __name__ == "__main__":
    unittest.main()
