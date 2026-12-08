#!/usr/bin/env python3
"""FILES-ESTIMACION (criterio 7): casos 1 a 4, con rojo antes del fix y verde después.

1. Files absolutos y relativos chocan en `lanzables()`.
2. El diff vivo del pedido (commiteado o sin commit) choca con los Files de otro ticket.
3. `entregar` acepta una ruta fuera de Files no nombrada en `## Decisiones fuera del ticket`
   (FILES-SOLO-SOLAPE: solo avisa por stdout); la nombrada también pasa.
4. `candados` marca el skip agregado a un test existente, no el de un test nuevo.

Sin fix los casos 1, 2 (ambos) y 3-A fallan; con el fix pasan los cinco.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)
from core import receipt_contract as contrato  # noqa: E402
from core import rust_puente  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import core.projects as proyectos  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402
from dw_fixture import DevWorktreeFixture, DevWorktreeHelpers, salta_en_rapido  # noqa: E402
from integracion import integracion  # noqa: E402
from unit.board import test_solape_a_la_linea as base  # noqa: E402
import worktree_fixture  # noqa: E402

RAIZ = Path(HERE).parent.parent


class ConRegistro(object):
    """Gestión y repo temporales registrados: `_repo_de` resuelve la ruta absoluta."""

    def registrar_repo(self):
        self.proj = os.path.join(self.tmp.name, "proj")
        os.makedirs(self.proj, exist_ok=True)
        self.casa = os.path.join(self.tmp.name, "relay")
        os.makedirs(self.casa, exist_ok=True)
        proyectos.registrar(self.proj, self.gestion, casa=self.casa)
        self._env = mock.patch.dict(os.environ, {"AGENT_RELAY_DIR": self.casa})
        self._env.start()
        self.addCleanup(self._env.stop)


class RutasNormalizadasTest(ConRegistro, base.SolapeALaLineaTest):
    def setUp(self):
        super().setUp()
        self.registrar_repo()

    def test_absoluta_y_relativa_chocan(self):
        self.filas([self.fila("T1", "pm/a"), self.fila("T2", "pm/b")])
        self.ticket("T1", [os.path.join(self.proj, "scripts/x.py")])
        self.ticket("T2", ["scripts/x.py"])
        self.linea("a", pm="PM-a")
        self.pedido("ped-t1", "T1", "a", integrada=False)
        self.assertEqual(self.por_ticket()["T2"]["motivo"], "espera a T1 en la línea a")


@integracion
@worktree_fixture.lento('crea repo y worktree con git real para medir el diff vivo')
class DiffVivoTest(ConRegistro, base.SolapeALaLineaTest):
    def setUp(self):
        super().setUp()
        self.registrar_repo()
        self._git("init", "-q", "-b", "main", repo=self.proj)
        self._git("config", "user.email", "t@t", repo=self.proj)
        self._git("config", "user.name", "t", repo=self.proj)
        os.makedirs(os.path.join(self.proj, "scripts"), exist_ok=True)
        Path(self.proj, "scripts/base.txt").write_text("base\n")
        self._git("add", "scripts/base.txt", repo=self.proj)
        self._git("commit", "-qm", "base", repo=self.proj)
        self.base = self._git("rev-parse", "HEAD", repo=self.proj)
        self._git("branch", "ped-t1", repo=self.proj)
        self.wt = os.path.join(self.tmp.name, "wt-t1")
        self._git("worktree", "add", "-q", self.wt, "ped-t1", repo=self.proj)

    def _git(self, *args, repo=None):
        return subprocess.run(["git", "-C", repo or self.proj, *args],
                              capture_output=True, text=True, check=True).stdout.strip()

    def pedido_git(self):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        entry = {"id": "ped-t1", "pm": "PM-a", "ticket": "T1", "session": "ses-ped-t1",
                 "status": "pending", "linea": "a", "project": self.proj,
                 "branch": "ped-t1", "base": self.base, "directory": self.wt}
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entry) + "\n")
        with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), "a", encoding="utf-8") as f:
            f.write("ses-ped-t1\n")
        with open(os.path.join(self.root, ".lanzar", "ped-t1.delivery"), "w", encoding="utf-8") as f:
            json.dump({"id": "ped-t1", "ticket": "T1", "status": "delivered", "linea": "a"}, f)

    def escenario(self, nombre):
        self.filas([self.fila("T1", "pm/a"), self.fila("T2", "pm/b")])
        self.ticket("T1", ["scripts/otro.py"])
        self.ticket("T2", [nombre])
        self.linea("a", pm="PM-a")
        self.pedido_git()

    def commitar(self, ruta, texto):
        Path(self.wt, ruta).write_text(texto, encoding="utf-8")
        self._git("add", ruta, repo=self.wt)
        self._git("commit", "-qm", texto.strip(), repo=self.wt)

    def test_diff_commiteado_del_worktree_bloquea(self):
        self.escenario("scripts/x.py")
        self.commitar("scripts/x.py", "x\n")
        self.assertEqual(self.por_ticket()["T2"]["motivo"], "espera a T1 en la línea a")

    def test_diff_sin_commit_del_worktree_bloquea(self):
        self.escenario("scripts/y.py")
        Path(self.wt, "scripts/y.py").write_text("y sin commit\n")
        self.assertEqual(self.por_ticket()["T2"]["motivo"], "espera a T1 en la línea a")


@salta_en_rapido
@worktree_fixture.lento('crea worktree, commitea y entrega con git real')
class EntregarVsFilesTest(DevWorktreeFixture, DevWorktreeHelpers, unittest.TestCase):
    def preparar(self, decisiones):
        tickets = self.root.parent / "epic-x" / "tickets"
        tickets.mkdir(parents=True, exist_ok=True)
        (tickets / "T-1.md").write_text("# T-1\n\n## Files\n\n- `scripts/declarado.txt`\n")
        entry = self.launch()
        sha = self.commit_archivo(entry, "scripts/fuera.txt", "fuera\n")
        reportes = self.root.parent / "epic-x" / "reports"
        reportes.mkdir(parents=True, exist_ok=True)
        (reportes / "T-1.md").write_text(
            f"SHA: {sha}\n## Decisiones fuera del ticket\n{decisiones}\n")
        return entry, sha

    # NOTE (FILES-SOLO-SOLAPE): `test_ruta_fuera_de_files_sin_nombrar_se_rechaza`
    # was deleted here. Replacement in Rust:
    # `outside_files_unnamed_only_notifies_never_blocks` and
    # `off_estimate_paths_alone_never_fail_the_rules`
    # (crates/relay-engine/tests/delivery_check.rs).

    def test_ruta_fuera_de_files_nombrada_se_acepta(self):
        entry, sha = self.preparar("- `scripts/fuera.txt`: lo pide el contrato del gate")
        resultado = dw_entrega.deliver(str(self.root), entry["id"], sha, entry["directory"])
        self.assertIn("id", resultado)


@integracion
@worktree_fixture.lento('commitea en repo git temporal para medir candados')
class SkipsCandadosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = self.tmp.name
        self._git("init", "-q", "-b", "main")
        self._git("config", "user.email", "t@t")
        self._git("config", "user.name", "t")
        os.makedirs(os.path.join(self.repo, "scripts", "tests"), exist_ok=True)
        self.viejo = "import unittest\nclass V(unittest.TestCase):\n    def test_a(self):\n        self.assertTrue(True)\n"
        self._escribir("scripts/tests/test_viejo.py", self.viejo)
        self._git("add", ".")
        self._git("commit", "-qm", "base")
        self.base = self._git("rev-parse", "HEAD")

    def _git(self, *args):
        return subprocess.run(["git", "-C", self.repo, *args],
                              capture_output=True, text=True, check=True).stdout.strip()

    def _escribir(self, ruta, texto, commit=None):
        Path(self.repo, ruta).write_text(texto, encoding="utf-8")
        if commit:
            self._git("add", ruta)
            self._git("commit", "-qm", commit)
            return self._git("rev-parse", "HEAD")
        return None

    def _neto(self, base, head):
        """Diff neto base..head por el camino real (RUST-41 R6): git + `relay gate`.

        Reemplazo del `locks.removed_net` borrado.
        """
        diff = subprocess.run(["git", "-C", self.repo, "diff", "--unified=3", base, head, "--"],
                              capture_output=True, text=True, timeout=30).stdout
        pruebas = contrato.pruebas_en_diff(diff, self.repo)
        if not pruebas:
            return []
        hallados = rust_puente.llamar("gate", {"op": "candado.escanear", "diff": diff,
                                               "referencia": head, "pruebas": pruebas})["hallados"]
        return [(h["referencia"], h["ruta"], h["linea"]) for h in hallados]

    def test_skip_en_test_existente_es_candado(self):
        head = self._escribir("scripts/tests/test_viejo.py",
                              self.viejo.replace("    def test_a",
                                                 "    @unittest.skip(\"ajeno\")\n    def test_a"),
                              "saltar test ajeno")
        encontrados = self._neto(self.base, head)
        self.assertTrue(any("skip" in linea for _, _, linea in encontrados), encontrados)

    def test_test_nuevo_con_skip_no_es_candado(self):
        head = self._escribir("scripts/tests/test_nuevo.py",
                              "@unittest.skip(\"nuevo\")\nclass N(unittest.TestCase):\n"
                              "    def test_b(self):\n        self.assertTrue(True)\n",
                              "agrega test saltado")
        self.assertEqual(self._neto(self.base, head), [])


class TextosSinStopTest(unittest.TestCase):
    def test_frase_vieja_de_stop_por_files_no_aparece(self):
        rutas = ("scripts/launcher/launch.py", "templates/TICKET.md", "templates/PROMPT.md",
                 "references/prompts.md", "references/evidence.md")
        for ruta in rutas:
            texto = (RAIZ / ruta).read_text(encoding="utf-8")
            self.assertNotIn("corre solo los tests de tus Files", texto, ruta)
            self.assertNotIn("Out of scope: everything else", texto, ruta)
            self.assertRegex(texto, r"(?i)estima|estimaci[oó]n", ruta)


for _clase in (RutasNormalizadasTest, DiffVivoTest):
    for _n in (n for n in dir(base.SolapeALaLineaTest) if n.startswith("test_")):
        setattr(_clase, _n, None)
del _clase, _n  # el loader no debe ver el bucle como una clase de test más


if __name__ == "__main__":
    unittest.main()
