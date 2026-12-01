import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from integracion import salta_en_rapido
from unittest.mock import patch
from worktree_fixture import lento  # noqa: E402

import sweep.stale_worktrees as sw  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402


def sh(cwd, *args):
    subprocess.run(args, cwd=cwd, check=True, capture_output=True)


class StaleWorktreesFixture:
    """Fixture compartido sin metodos test: las clases TestCase lo mezclan.

    Antes `ReapTest` heredaba de `StaleWorktreesTest` y discovery volvia
    a recoger sus 2 casos con la misma preparacion. Ahora ambas clases
    mezclan este fixture sin heredar casos entre si.
    """

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.join(self.tmp.name, "repo")
        os.mkdir(self.repo)
        sh(self.repo, "git", "init", "-q", "-b", "main")
        sh(self.repo, "git", "-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q",
           "--allow-empty", "-m", "base")
        with open(os.path.join(self.repo, ".gitignore"), "w") as f:
            f.write("node_modules/\n")
        sh(self.repo, "git", "add", ".gitignore")
        sh(self.repo, "git", "-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "-m", "ig")

    def tearDown(self):
        self.tmp.cleanup()

    def add(self, name, branch=None):
        path = os.path.join(self.tmp.name, name)
        args = ["git", "worktree", "add", "-q"] + (["-b", branch] if branch else ["--detach"])
        sh(self.repo, *args, path, "main")
        return path

    def state(self, path, busy=frozenset()):
        return sw.classify(self.repo, path, "main", set(busy))

    def all_branches(self):
        return subprocess.run(["git", "-C", self.repo, "branch", "--list",
                               "--format=%(refname:short)"],
                              capture_output=True, text=True).stdout.split()

    def locked(self, path):
        out = subprocess.run(["git", "-C", self.repo, "worktree", "list", "--porcelain"],
                             capture_output=True, text=True).stdout
        target = os.path.realpath(path)
        for block in out.split("\n\n"):
            lines = block.splitlines()
            if lines and lines[0].startswith("worktree ") and \
                    os.path.realpath(lines[0][len("worktree "):]) == target:
                return any(l.startswith("locked") for l in lines[1:])
        return False

    def branches(self):
        return subprocess.run(["git", "-C", self.repo, "branch", "--list", "conserva/*",
                               "--format=%(refname:short)"],
                              capture_output=True, text=True).stdout.split()

    def archivos_de(self, rama):
        """Archivos de una rama conservada: git vive en el fixture, no en el test (T1)."""
        return subprocess.run(["git", "-C", self.repo, "ls-tree", "-r", "--name-only",
                               rama], capture_output=True, text=True).stdout

    def add_dev(self, name, pid, *, session="s-1", registrar=True):
        """Worktree con metadata de dev y su registro de lanzamiento en el buzón."""
        branch = f"dev/{pid}"
        path = self.add(name, branch=branch)
        gd = subprocess.run(["git", "-C", path, "rev-parse", "--absolute-git-dir"],
                            capture_output=True, text=True).stdout.strip()
        gestion = os.path.join(self.tmp.name, "gestion")
        lanzar = os.path.join(gestion, "inbox", ".lanzar")
        os.makedirs(lanzar, exist_ok=True)
        meta = {"id": pid, "project": self.repo, "branch": branch, "base": "main",
                "gestion": gestion, "directory": os.path.realpath(path), "session": session}
        with open(os.path.join(gd, "scrum-dev.json"), "w") as f:
            json.dump(meta, f)
        if registrar:
            with open(os.path.join(lanzar, "log"), "a") as f:
                f.write(json.dumps({"id": pid, "session": session, "status": "pending"}) + "\n")
        return path, lanzar

@salta_en_rapido
@lento('git real con worktrees: clasificación de estados y salida del main')
class StaleWorktreesTest(StaleWorktreesFixture, unittest.TestCase):
    def test_each_state(self):
        clean = self.add("clean")
        os.makedirs(os.path.join(clean, "node_modules"))  # ignored: still removable
        self.assertEqual(self.state(clean), "REMOVABLE")

        dirty = self.add("dirty")
        with open(os.path.join(dirty, "x.txt"), "w") as f:
            f.write("x")
        self.assertEqual(self.state(dirty), "DIRTY")

        ahead = self.add("ahead", branch="feat")
        sh(ahead, "git", "-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q",
           "--allow-empty", "-m", "new")
        self.assertTrue(self.state(ahead).startswith("AHEAD    (1 commits"))

        busy = {os.path.join(os.path.realpath(clean), "sub")}
        self.assertEqual(self.state(clean, busy), "IN USE")

    def test_main_worktree_is_never_listed_and_exit_code(self):
        self.assertEqual(sw.worktrees(self.repo), [])
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(sw.main([self.repo]), 0)
            self.add("clean")
            self.assertEqual(sw.main([self.repo]), 1)
            self.assertEqual(sw.main([self.repo, "--base", "nope"]), 2)


@salta_en_rapido
@lento('reap con git real: worktrees, ramas conservadas y fallos simulados')
class ReapTest(StaleWorktreesFixture, unittest.TestCase):
    """--reap: nothing that holds work is lost, and nothing recent or in use goes."""

    def _head(self, path):
        """HEAD del worktree del fixture, fuera del cuerpo del test (T1)."""
        return subprocess.run(["git", "-C", path, "rev-parse", "HEAD"],
                              capture_output=True, text=True).stdout.strip()

    @staticmethod
    def _fallo_git(args, mensaje):
        """Fallo simulado de git, fuera del cuerpo del test (T1)."""
        return subprocess.CompletedProcess(args, 128, "", mensaje)

    def age(self, path, hours):
        gitdir = subprocess.run(["git", "-C", path, "rev-parse", "--absolute-git-dir"],
                                capture_output=True, text=True).stdout.strip()
        old = time.time() - hours * 3600
        for f in ("HEAD", "index", os.path.join("logs", "HEAD")):
            if os.path.exists(os.path.join(gitdir, f)):
                os.utime(os.path.join(gitdir, f), (old, old))

    def test_stale_ones_go_and_their_work_survives_as_a_branch(self):
        clean, dirty, recent, busy = (self.add(n) for n in ("clean", "dirty", "recent", "busy"))
        with open(os.path.join(dirty, "nuevo.txt"), "w") as f:
            f.write("trabajo sin commitear")
        os.makedirs(os.path.join(dirty, "node_modules"))  # ignored: never saved
        with open(os.path.join(dirty, "node_modules", "x"), "w") as f:
            f.write("x")
        for p in (clean, dirty, busy):
            self.age(p, 48)
        lines = sw.reap(self.repo, "main", {os.path.realpath(busy)}, older=24)

        self.assertFalse(os.path.exists(clean), lines)
        self.assertFalse(os.path.exists(dirty), lines)
        self.assertTrue(os.path.exists(recent), lines)
        self.assertTrue(os.path.exists(busy), lines)
        self.assertEqual(self.branches(), ["conserva/wt-dirty"])
        files = self.archivos_de("conserva/wt-dirty")
        self.assertIn("nuevo.txt", files)
        self.assertNotIn("node_modules", files)
        self.assertEqual(sorted(os.path.realpath(p) for p in sw.worktrees(self.repo)),
                         sorted(os.path.realpath(p) for p in (recent, busy)))

    def test_ahead_detached_commits_stay_reachable_and_saves_never_overwrite(self):
        ahead = self.add("again")
        sh(ahead, "git", "-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q",
           "--allow-empty", "-m", "solo aqui")
        sha = self._head(ahead)
        sh(self.repo, "git", "branch", "conserva/wt-again", "main")  # an earlier save
        self.age(ahead, 48)
        lines = sw.reap(self.repo, "main", set(), older=24)
        self.assertFalse(os.path.exists(ahead), lines)
        self.assertIn(f"conserva/wt-again-{sha[:8]}", self.branches())
        self.assertIn("conserva/wt-again", self.branches())

    def test_error_al_guardar_no_borra_el_worktree(self):
        dirty = self.add("fallo-guardado")
        filename = os.path.join(dirty, "nuevo.txt")
        with open(filename, "w") as f:
            f.write("trabajo que debe sobrevivir")
        self.age(dirty, 48)
        original = sw.git
        def falla_add(repo, *args, **kw):
            if args[:2] == ("add", "-A"):
                return self._fallo_git(args, "fallo simulado de git add")
            return original(repo, *args, **kw)
        with patch.object(sw, "git", side_effect=falla_add):
            lines = sw.reap(self.repo, "main", set(), older=24)
        self.assertTrue(os.path.isfile(filename), lines)
        self.assertIn("FAILED", "\n".join(lines))
        self.assertEqual(self.branches(), [])

    def test_error_al_inspeccionar_no_se_confunde_con_limpio(self):
        dirty = self.add("fallo-inspeccion")
        filename = os.path.join(dirty, "nuevo.txt")
        with open(filename, "w") as f:
            f.write("trabajo sin commitear")
        self.age(dirty, 48)
        original = sw.git
        def falla_status(repo, *args, **kw):
            if "status" in args:
                return self._fallo_git(args, "fallo simulado de status")
            return original(repo, *args, **kw)
        with patch.object(sw, "git", side_effect=falla_status):
            lines = sw.reap(self.repo, "main", set(), older=24)
        self.assertTrue(os.path.isfile(filename), lines)
        self.assertIn("FAILED", "\n".join(lines))

    def test_dry_run_touches_nothing(self):
        dirty = self.add("dirty")
        with open(os.path.join(dirty, "x.txt"), "w") as f:
            f.write("x")
        self.age(dirty, 48)
        lines = sw.reap(self.repo, "main", set(), older=24, dry=True)
        self.assertTrue(os.path.exists(os.path.join(dirty, "x.txt")))
        self.assertEqual(self.branches(), [])
        self.assertTrue(lines[0].startswith("would remove"), lines)

    def test_idle_postgres_only_under_the_agents_root_without_clients(self):
        root = os.path.join(self.tmp.name, "opencode")
        dirs = {n: os.path.join(root, n, "pgdata") for n in ("idle", "client", "fresh")}
        for d in dirs.values():
            os.makedirs(os.path.join(d, "pg_wal"))
            open(os.path.join(d, "pg_wal", "000001"), "w").close()
        for n in ("idle", "client"):
            wal = os.path.join(dirs[n], "pg_wal", "000001")
            os.utime(wal, (time.time() - 48 * 3600,) * 2)
        outside = os.path.join(self.tmp.name, "mine", "pgdata")
        pg = "/opt/pg/bin/postgres"
        procs = [(10, 1, f"{pg} -D {dirs['idle']} -p 1"),
                 (11, 10, "postgres: checkpointer"),
                 (12, 10, "postgres: logical replication launcher"),
                 (20, 1, f"{pg} -D {dirs['client']} -p 2"),
                 (21, 20, "postgres: app_user portafolio [local] idle"),
                 (30, 1, f"{pg} -D {dirs['fresh']} -p 3"),
                 (40, 1, f"{pg} -D {outside} -p 4")]
        found = sw.idle_postgres(root, older=24, procs=procs)
        self.assertEqual(found, [("/opt/pg/bin/pg_ctl", dirs["idle"])])


@salta_en_rapido
class HuerfanoReapTest(StaleWorktreesFixture, unittest.TestCase):
    """El barrido retira el worktree de un dev muerto sin entrega y conserva su rama."""

    def age(self, path, hours):
        gitdir = subprocess.run(["git", "-C", path, "rev-parse", "--absolute-git-dir"],
                                capture_output=True, text=True).stdout.strip()
        old = time.time() - hours * 3600
        for f in ("HEAD", "index", os.path.join("logs", "HEAD")):
            if os.path.exists(os.path.join(gitdir, f)):
                os.utime(os.path.join(gitdir, f), (old, old))

    @lento('reap con git real: retira el worktree muerto y conserva cambio y rama')
    def test_sin_recibo_y_terminal_se_retira_y_conserva_cambio_y_rama(self):
        path, _ = self.add_dev("huerfano", "HUERFANO-1")
        cambio = os.path.join(path, "cambio.txt")
        with open(cambio, "w") as f:
            f.write("trabajo sin commitear")
        self.age(path, 48)
        with patch.object(wake_nucleo, "estado_pedido", return_value="terminal"):
            lines = sw.reap(self.repo, "main", set(), older=24)
        joined = "\n".join(lines)
        self.assertIn("removed", joined)
        self.assertFalse(os.path.exists(path), joined)
        self.assertFalse(os.path.exists(cambio), joined)
        self.assertIn("dev/HUERFANO-1", self.all_branches(), joined)
        self.assertIn("conserva/wt-huerfano", self.branches(), joined)
        files = self.archivos_de("conserva/wt-huerfano")
        self.assertIn("cambio.txt", files)

    @lento('reap con git real: decide kept por recibo delivered')
    def test_con_recibo_delivered_sigue_kept(self):
        path, lanzar = self.add_dev("con-recibo", "CON-RECIBO")
        open(os.path.join(lanzar, "CON-RECIBO.delivery"), "w").close()
        self.age(path, 48)
        with patch.object(wake_nucleo, "estado_pedido", return_value="terminal"):
            lines = sw.reap(self.repo, "main", set(), older=24)
        joined = "\n".join(lines)
        self.assertTrue(os.path.exists(path), joined)
        self.assertIn("kept", joined)
        self.assertEqual(self.branches(), [], joined)

    @lento('reap con git real: decide kept por pedido vivo')
    def test_con_pedido_vivo_sigue_kept(self):
        path, _ = self.add_dev("vivo", "VIVO-1")
        self.age(path, 48)
        with patch.object(wake_nucleo, "estado_pedido", return_value="vivo"):
            lines = sw.reap(self.repo, "main", set(), older=24)
        joined = "\n".join(lines)
        self.assertTrue(os.path.exists(path), joined)
        self.assertIn("kept", joined)
        self.assertEqual(self.branches(), [], joined)

    @lento('reap con git real: decide kept sin registro de lanzamiento')
    def test_sin_registro_de_lanzamiento_no_se_retira(self):
        path, _ = self.add_dev("sin-registro", "SIN-REG", registrar=False)
        self.age(path, 48)
        with patch.object(wake_nucleo, "estado_pedido", return_value="terminal"):
            lines = sw.reap(self.repo, "main", set(), older=24)
        joined = "\n".join(lines)
        self.assertTrue(os.path.exists(path), joined)
        self.assertIn("kept", joined)
        self.assertEqual(self.branches(), [], joined)

    @lento('reap con git real: retira el worktree con candado y conserva rama y cambio')
    def test_huerfano_con_candado_se_retira_y_conserva_rama_y_cambio(self):
        path, _ = self.add_dev("huerfano-candado", "HUERFANO-2")
        with open(os.path.join(path, "cambio.txt"), "w") as f:
            f.write("trabajo sin commitear")
        sh(self.repo, "git", "worktree", "lock", path)
        self.assertTrue(self.locked(path))
        self.age(path, 48)
        with patch.object(wake_nucleo, "estado_pedido", return_value="terminal"):
            lines = sw.reap(self.repo, "main", set(), older=24)
        joined = "\n".join(lines)
        self.assertIn("removed", joined)
        self.assertFalse(os.path.exists(path), joined)
        self.assertFalse(self.locked(path), joined)
        self.assertIn("dev/HUERFANO-2", self.all_branches(), joined)
        self.assertIn("conserva/wt-huerfano-candado", self.branches(), joined)
        files = self.archivos_de("conserva/wt-huerfano-candado")
        self.assertIn("cambio.txt", files)

    @lento('reap con git real: decide kept por recibo y candado')
    def test_con_recibo_y_candado_sigue_kept_y_candado(self):
        path, lanzar = self.add_dev("recibo-candado", "RECIBO-CANDADO")
        open(os.path.join(lanzar, "RECIBO-CANDADO.delivery"), "w").close()
        sh(self.repo, "git", "worktree", "lock", path)
        self.age(path, 48)
        with patch.object(wake_nucleo, "estado_pedido", return_value="terminal"):
            lines = sw.reap(self.repo, "main", set(), older=24)
        joined = "\n".join(lines)
        self.assertIn("kept", joined)
        self.assertTrue(os.path.exists(path), joined)
        self.assertTrue(self.locked(path), joined)
        self.assertEqual(self.branches(), [], joined)

    @lento('reap con git real: worktree no dev con candado sigue kept')
    def test_worktree_no_dev_con_candado_no_se_le_quita(self):
        path = self.add("candado-no-dev")
        sh(self.repo, "git", "worktree", "lock", path)
        self.age(path, 48)
        lines = sw.reap(self.repo, "main", set(), older=24)
        joined = "\n".join(lines)
        self.assertTrue(os.path.exists(path), joined)
        self.assertTrue(self.locked(path), joined)
        self.assertEqual(self.branches(), [], joined)


if __name__ == "__main__":
    unittest.main()
