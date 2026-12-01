"""Candado 2026-11-04: el trinquete acepta solo los fallos conocidos, exige sacar los arreglados, no
deja crecer la lista y rechaza una suite que no terminó. Y el pre-push rechaza un commit que solo
compila con cambios sin commit del árbol compartido."""
import os
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from worktree_fixture import lento

HERE = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
import gate.ratchet as trinquete  # noqa: E402

HOOKS = os.path.join(HERE, "..", "hooks")


def git_en(cwd, *args):
    """Git real del fixture, fuera del cuerpo del test."""
    r = subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args], cwd=cwd,
                       capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr


def node_log(fails):
    body = ["✔ always passes (1.2ms)"] + [f"✖ {f} (3.4ms)" for f in fails]
    summary = ["✖ failing tests:", ""] + [f"✖ {f} (3.4ms)" for f in fails] if fails else []
    return "\n".join(body + [f"ℹ tests {len(fails) + 1}", f"ℹ fail {len(fails)}"] + summary) + "\n"


class TrinqueteTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.lista = self.file("# comment\n\nA (4, static): old\nB: also old\n")

    def tearDown(self):
        self.tmp.cleanup()

    def file(self, text):
        fd, path = tempfile.mkstemp(dir=self.tmp.name)
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            f.write(text)
        return path

    def suite(self, log, lista=None, *extra):
        return trinquete.main(["suite", self.file(log), lista or self.lista, *extra])

    def test_exactly_the_known_failures_pass(self):
        self.assertEqual(self.suite(node_log(["A (4, static): old", "B: also old"])), 0)

    def test_a_new_failure_is_rejected_among_known_ones(self):
        self.assertEqual(self.suite(node_log(["A (4, static): old", "B: also old", "C: new"])), 1)

    def test_a_fixed_test_must_leave_the_list(self):
        self.assertEqual(self.suite(node_log(["A (4, static): old"])), 1)

    def test_a_suite_without_summary_is_rejected(self):
        self.assertEqual(self.suite("Error: cannot load x.test.ts\n", self.file("")), 1)

    def test_the_list_can_shrink_but_not_grow(self):
        parent = self.file("A (4, static): old\nB: also old\n")
        self.assertEqual(trinquete.main(["list", self.file("A (4, static): old\n"), parent]), 0)
        self.assertEqual(trinquete.main(["list", self.file("A (4, static): old\nC: new\n"), parent]), 1)
        self.assertEqual(trinquete.main(["list", self.file("C: new\n"), os.path.join(self.tmp.name, "absent")]), 1)

    def test_other_runners_through_regexes(self):
        log = "FAILED tests/test_x.py::test_a\n==== 1 failed, 3 passed in 0.12s ====\n"
        args = ["--fail-re", r"^FAILED (\S+)", "--summary-re", r"^=+ .* in [0-9.]+s"]
        self.assertEqual(self.suite(log, self.file("tests/test_x.py::test_a\n"), *args), 0)
        self.assertEqual(self.suite(log, self.file(""), *args), 1)


    def test_colored_output_is_read_like_plain(self):
        # G-47 costos 2026-11-25: vitest con color (FORCE_COLOR en el entorno del gate)
        # escribe "\x1b[2m Test Files \x1b[22m..." y " \x1b[31mFAIL\x1b[39m  x"; sin
        # quitar los códigos ANSI el resumen no matchea y se rechaza una suite completa.
        e = "\x1b"
        log = (f" {e}[41m{e}[1m FAIL {e}[22m{e}[49m  a.test.ts > caso viejo\n"
               f" FAIL  a.test.ts > caso viejo\n"
               f"{e}[2m Test Files {e}[22m {e}[1m{e}[31m1 failed{e}[39m{e}[22m (1)\n")
        args = ["--fail-re", r"^ FAIL  (.*)$", "--summary-re", r"^ Test Files  "]
        self.assertEqual(self.suite(log, self.file("a.test.ts > caso viejo\n"), *args), 0)
        self.assertEqual(self.suite(log, self.file(""), *args), 1)

@lento('dos repos git reales con bare y hook de pre-push')
@salta_en_rapido
class PrePushTest(unittest.TestCase):
    def test_a_commit_that_builds_only_with_uncommitted_changes_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            remote, local = os.path.join(tmp, "r"), os.path.join(tmp, "l")
            git_en(tmp, "init", "-q", "--bare", remote)
            git_en(tmp, "init", "-q", "-b", "main", local)
            git_en(local, "config", "core.hooksPath", os.path.abspath(HOOKS))
            # The «build»: every name a.txt asks for must be defined in b.txt.
            git_en(local, "config", "prepush.cmd", "grep -qxFf a.txt b.txt")
            git_en(local, "remote", "add", "origin", remote)
            for name, text in {"a.txt": "f\n", "b.txt": "f\n"}.items():
                with open(os.path.join(local, name), "w") as fh:
                    fh.write(text)
            git_en(local, "add", ".")
            git_en(local, "commit", "-qm", "base")
            with open(os.path.join(local, "b.txt"), "w") as fh:
                fh.write("f\ng\n")
            with open(os.path.join(local, "a.txt"), "w") as fh:
                fh.write("g\n")
            git_en(local, "commit", "-q", "--only", "a.txt", "-m", "uses g")
            code, out = git_en(local, "push", "-q", "origin", "main")
            self.assertNotEqual(code, 0, out)
            self.assertIn("does not build in a clean worktree", out)
            self.assertNotEqual(git_en(remote, "rev-parse", "--verify", "-q", "main")[0], 0)
            git_en(local, "commit", "-q", "--only", "b.txt", "-m", "defines g")
            code, out = git_en(local, "push", "-q", "origin", "main")
            self.assertEqual(code, 0, out)


if __name__ == "__main__":
    unittest.main()
