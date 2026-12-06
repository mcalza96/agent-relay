"""ROJO-SOLO-TESTS: un PR que solo toca tests declarados no corre el rojo.

Candados: (1) registra sin --sin-rojo con `sin_rojo` literal en el recibo;
(2) el PR mixto sigue exigiendo rojo; (3) sin `tests_glob` declarado no hay
excepción; (4) `mergear` acepta la excepción automática sin OK del dueño.
"""
import os
import unittest
from pathlib import Path

from gate import runner as dw_gate; from worktree import preview as dw_preview  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402
from dw_fixture import DevWorktreeFixture  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

BASE, HEAD = "a" * 40, "b" * 40
SOLO_TESTS = dw_gate.SOLO_TESTS


@salta_en_rapido
@lento("git real y cola: recibo y merge sin OK del dueño")
class SoloTestsIntegracionTest(DevWorktreeFixture, unittest.TestCase):
    """Punta a punta con git y cola: recibo y merge sin OK del dueño."""

    def _declarar_glob(self):
        config = config_local(self.project)
        config.write_text(config.read_text() + 'tests_glob = "test_*.py"\n')
        self.git("add", ".agent-relay/local.toml")
        self.git("commit", "-qm", "declara el directorio de tests")
        self.git("push", "-q", "origin", "main")

    def _cambiar_solo_tests(self, entry):
        prueba = Path(entry["directory"]) / "test_solo.py"
        prueba.write_text("import unittest\nclass T(unittest.TestCase):\n"
                          "    def test_ok(self): self.assertTrue(True)\n")
        self.git("add", "test_solo.py", repo=entry["directory"])
        self.git("commit", "-qm", "solo tests", repo=entry["directory"])
        return self.git("rev-parse", "HEAD", repo=entry["directory"])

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
        resultado = self.mergear_por_fila(sha)
        self.assertEqual(resultado["status"], "closed")


if __name__ == "__main__":
    unittest.main()
