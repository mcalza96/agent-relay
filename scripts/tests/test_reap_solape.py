"""EJEC-RL: candado anti-solape de wake.py --reap.

Dos --reap sobre el mismo repo no corren a la vez: flock no bloqueante por repo
en git-common-dir/reap.lock; el segundo sale con código 0 y deja línea en
.wakes.log. Determinista y sin time.sleep: la simultaneidad se coordina con
threading.Event, nunca con esperas.
"""
import contextlib
import fcntl
import io
import os
import sqlite3
import subprocess
import sys
import tempfile
import threading
import unittest

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import wake  # noqa: E402


class DobleReapTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        self.root = os.path.join(self.repo, "inbox")
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(self.root)
        with open(os.path.join(self.repo, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        self._db = wake.DB
        wake.DB = os.path.join(self.tmp.name, "opencode.db")
        db = sqlite3.connect(wake.DB)
        db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        db.commit()
        db.close()

    def tearDown(self):
        wake.DB = self._db
        self.tmp.cleanup()

    def wakes(self):
        try:
            with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
                return f.read()
        except FileNotFoundError:
            return ""

    def test_dos_reap_simultaneos_solo_uno_trabaja(self):
        entrado = threading.Event()
        suelta = threading.Event()
        real = wake.reap_finished

        def lento(repo, *a, **k):
            entrado.set()
            suelta.wait()  # el primer reap trabaja hasta que el test lo suelta
            return ["trabajo t1"]

        wake.reap_finished = lento
        try:
            primero = {}

            def corre_primero():
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    primero["rc"] = wake.main(["--reap", self.repo])
                primero["out"] = buf.getvalue()

            t1 = threading.Thread(target=corre_primero)
            t1.start()
            self.assertTrue(entrado.wait(timeout=30))  # t1 ya tomó el candado
            buf2 = io.StringIO()
            with contextlib.redirect_stdout(buf2):
                rc2 = wake.main(["--reap", self.repo])
            out2 = buf2.getvalue()
            suelta.set()
            t1.join(timeout=30)
        finally:
            wake.reap_finished = real
        self.assertFalse(t1.is_alive())
        # el segundo sale con 0 sin hacer nada y deja su línea en el log
        self.assertEqual(rc2, 0)
        self.assertIn("otro reap en curso", out2)
        self.assertNotIn("trabajo t1", out2)
        self.assertIn("otro reap en curso", self.wakes())
        # el primero sí trabajó
        self.assertEqual(primero["rc"], 0)
        self.assertIn("trabajo t1", primero["out"])

    def test_sin_contencion_el_reap_trabaja(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = wake.main(["--reap", self.repo])
        self.assertEqual(rc, 0)
        self.assertNotIn("otro reap", buf.getvalue() + self.wakes())

    def test_worktrees_del_mismo_repo_comparten_candado(self):
        base = os.path.join(self.tmp.name, "real")
        wt = os.path.join(self.tmp.name, "wt")
        subprocess.run(["git", "init", base], check=True, capture_output=True)
        subprocess.run(["git", "-C", base, "-c", "user.email=t@t", "-c", "user.name=t",
                        "commit", "--allow-empty", "-m", "init"],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", base, "worktree", "add", wt],
                       check=True, capture_output=True)
        self.assertEqual(wake.reap_lock_path(wt), wake.reap_lock_path(base))
        # el mismo archivo: tomado desde el repo, el worktree no lo toma
        primero = open(wake.reap_lock_path(base), "w")
        fcntl.flock(primero, fcntl.LOCK_EX)
        try:
            segundo = open(wake.reap_lock_path(wt), "w")
            try:
                with self.assertRaises(BlockingIOError):
                    fcntl.flock(segundo, fcntl.LOCK_EX | fcntl.LOCK_NB)
            finally:
                segundo.close()
        finally:
            primero.close()


if __name__ == "__main__":
    unittest.main()
