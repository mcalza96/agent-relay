"""ROJO-SOLO-TESTS: un PR que solo toca tests declarados no corre el rojo.

Candados: (1) registra sin --sin-rojo con `sin_rojo` literal en el recibo;
(2) el PR mixto sigue exigiendo rojo; (3) sin `tests_glob` declarado no hay
excepción; (4) `mergear` acepta la excepción automática sin OK del dueño.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from dw import cierre as dw_cierre, gate as dw_gate, nucleo as dw_nucleo, preview as dw_preview  # noqa: E402
from dw import entrega as dw_entrega  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402

BASE, HEAD = "a" * 40, "b" * 40
SOLO_TESTS = dw_gate.SOLO_TESTS


class SoloTestsUnitTest(unittest.TestCase):
    """Dobles: ni git ni unittest reales."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.commondir = Path(self.tmp.name) / "common"
        self.commondir.mkdir()
        self.difflines = []
        self.headfiles = []
        self.corridas = []
        self.filas = []
        self.codigo = 1
        self.glob = "scripts/tests/test_*.py"
        for parche in (
            patch.object(dw_gate, "git", side_effect=self.git_falso),
            patch.object(dw_nucleo, "git", side_effect=self.git_falso),
            patch.object(dw_gate, "_correr_en_temporal", side_effect=self.correr_falso),
            patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: self.filas.append(f)),
            patch.object(dw_gate._contrato, "leer", side_effect=self.leer_falso),
            patch.object(dw_gate, "_tomar_candado_rojo"),
            patch.object(dw_gate, "_soltar_candado_rojo"),
        ):
            parche.start()
            self.addCleanup(parche.stop)

    def leer_falso(self, proyecto):
        return {"tests_glob": self.glob}

    def git_falso(self, repo, *args):
        if args == ("rev-parse", "--path-format=absolute", "--git-common-dir"):
            return str(self.commondir)
        if args[0] == "rev-parse" and args[1].endswith("^{commit}"):
            return args[1][:-9]
        if args[0] == "rev-parse" and ":" in args[1]:
            return "blob-de-" + args[1]
        if args[0] == "diff":
            return "\n".join(self.difflines)
        if args[0] == "ls-tree":
            return "\n".join(self.headfiles)
        if args[0] == "show":
            return "import unittest\n"
        raise AssertionError(f"git inesperado: {args}")

    def correr_falso(self, project, tip, comando, preparar=None, tope=None, despues=None, extra_env=None):
        self.corridas.append(comando)
        return self.codigo, "", None

    def rojo(self, **kwargs):
        return dw_gate._rojo_sin_fix("proyecto", BASE, HEAD, **kwargs)

    def test_candado_1_solo_tests_devuelve_la_excepcion_sin_correr_ni_fila(self):
        self.difflines = ["scripts/tests/test_a.py", "scripts/tests/test_b.py"]
        self.headfiles = list(self.difflines)
        self.assertEqual(self.rojo(), SOLO_TESTS)
        self.assertEqual(SOLO_TESTS, "solo tests: sin delta de producción")
        self.assertEqual((self.corridas, self.filas), ([], []))

    def test_candado_2_pr_mixto_sigue_exigiendo_el_rojo(self):
        self.difflines = ["scripts/tests/test_a.py", "src/app.py"]
        self.headfiles = list(self.difflines)
        self.codigo = 0  # los tests pasan sobre la base: sin excepción automática
        with self.assertRaisesRegex(ValueError, "pasan sobre la base"):
            self.rojo()
        self.assertEqual(len(self.corridas), 1)  # el rojo corre igual que hoy

    def test_candado_3_sin_directorio_declarado_falla_cerrado(self):
        self.difflines = ["scripts/tests/test_a.py"]
        self.headfiles = list(self.difflines)
        self.codigo = 0
        with patch.object(dw_gate._contrato, "leer", return_value={}):  # sin `tests_glob`
            with self.assertRaisesRegex(ValueError, "pasan sobre la base"):
                self.rojo()
        self.assertEqual(len(self.corridas), 1)

    def test_candado_4_exigir_rojo_acepta_la_excepcion_automatica(self):
        dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD, "sin_rojo": SOLO_TESTS}, 1)
        with self.assertRaisesRegex(ValueError, "sin rojo"):
            dw_cierre._exigir_rojo_registrado({"pr": 1, "pr_head": HEAD}, 1)

    def test_candado_4_mergear_acepta_automatica_y_rechaza_manual(self):
        class Salir(Exception):
            pass

        root = str(Path(self.tmp.name) / "gestion")
        with patch.object(dw_cierre, "_entry", side_effect=Salir), \
                patch.object(dw_cierre, "_rechazo_merge"):
            with self.assertRaises(Salir):  # pasó el guard y llegó a `_entry`
                dw_cierre.mergear(root, "pedido", None, "db", sin_rojo=SOLO_TESTS)
            with self.assertRaisesRegex(ValueError, "sin-rojo solo vale"):
                dw_cierre.mergear(root, "pedido", None, "db", sin_rojo="refactor")


@salta_en_rapido
@lento("git real y cola: recibo y merge sin OK del dueño")
class SoloTestsIntegracionTest(DevWorktreeFixture, unittest.TestCase):
    """Punta a punta con git y cola: recibo y merge sin OK del dueño."""

    def _declarar_glob(self):
        config = self.project / ".scrum.toml"
        config.write_text(config.read_text() + 'tests_glob = "test_*.py"\n')
        self.git("add", ".scrum.toml")
        self.git("commit", "-qm", "declara el directorio de tests")
        self.git("push", "-q", "origin", "main")

    def _cambiar_solo_tests(self, entry):
        prueba = Path(entry["directory"]) / "test_solo.py"
        prueba.write_text("import unittest\nclass T(unittest.TestCase):\n"
                          "    def test_ok(self): self.assertTrue(True)\n")
        self.git("add", "test_solo.py", repo=entry["directory"])
        self.git("commit", "-qm", "solo tests", repo=entry["directory"])
        return self.git("rev-parse", "HEAD", repo=entry["directory"])

    def _gh(self, *args):
        if args[:2] == ("pr", "merge"):
            self.git("merge", "--ff-only", self.pr_branch)
            self.merges.append(args)
            return ""
        oid = self.git("rev-parse", "main") if self.merges else None
        return json.dumps({"state": "MERGED" if self.merges else "OPEN",
                           "mergeCommit": {"oid": oid}})

    def test_candado_1_y_4_registra_y_mergea_sin_sin_rojo(self):
        self._declarar_glob()
        e = self.launch()
        sha = self._cambiar_solo_tests(e)
        dw_entrega.deliver(str(self.root), e["id"], sha, e["directory"])
        worktree_fixture.revisar_ok(str(self.root), e['id'], sha)
        recibo = self.register_pr(e, sha)  # sin --sin-rojo
        self.assertEqual(recibo["sin_rojo"], SOLO_TESTS)
        self.assertNotIn("rojo", recibo)

        dw_preview.register_preview(str(self.root), e["id"], 1, None, None, None, None)
        self.merges = []
        self.gh_extra = self._gh
        with patch.object(dw_cierre, "sync_main"):
            resultado = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(resultado["status"], "closed")
        self.assertEqual(len(self.merges), 1)


if __name__ == "__main__":
    unittest.main()
