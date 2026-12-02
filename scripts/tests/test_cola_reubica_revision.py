"""COLA-REUBICA-REVISION: una revisión `ok` vale para el commit entregado si
ambos dan el mismo árbol al fusionarse con main. Un `devuelve` sigue atado al
commit exacto. Criterios 1 a 4 con doble de `fila_merge.misma_fusion` (sin
subprocess ni git). La fixture vive en un mixin sin `test_*`: heredar la clase
de tests ponía los diez métodos de MOTOR-REVISAR dos veces en discovery.
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from gate import merge_row as fila_merge; from worktree import review as revision  # noqa: E402
from unit.cli.test_motor_revisar import PEDIDO, PR, SHA, SHA_NUEVO, PM, TICKET  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


class FixtureRevision:
    """La fixture de MOTOR-REVISAR, sin un solo `test_*` que discovery recoja."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.project = self.base / "app"
        self.project.mkdir()
        self.gestion = self.base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        self.root.mkdir()
        (self.root / ".lanzar").mkdir()
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n')
        self._firmas(SHA)
        self._firmas(SHA_NUEVO)
        self._recibo({"id": PEDIDO, "status": "delivered", "commit": SHA,
                      "pr": PR, "ticket": TICKET, "project": str(self.project)})
        (self.root / ".lanzar" / "log").write_text(
            json.dumps({"id": PEDIDO, "ticket": TICKET, "pm": PM,
                        "project": str(self.project)}) + "\n")
        (self.gestion / "epic-test").mkdir()
        (self.gestion / "epic-test" / "STATUS.md").write_text(
            "| Ticket | Título | PM | State | Depende | Notas | Updated |\n"
            "| --- | --- | --- | --- | --- | --- | --- |\n"
            f"| {TICKET} | revisión | {PM} | pending | — | | 2026-11-27 |\n")

    def tearDown(self):
        self.tmp.cleanup()

    def _firmas(self, sha):
        ruta = self.gestion / ".sesiones/aprobaciones.jsonl"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        with ruta.open("a") as archivo:
            for rol in ("po", "tecnica"):
                archivo.write(json.dumps({"pr": PR, "sha": sha, "por": rol}) + "\n")

    def _recibo(self, datos):
        (self.root / ".lanzar" / f"{PEDIDO}.delivery").write_text(json.dumps(datos))

    def _datos(self):
        return json.loads((self.root / ".lanzar" / f"{PEDIDO}.delivery").read_text())


class ColaReubicaRevisionTest(FixtureRevision, unittest.TestCase):
    """Solo los cuatro criterios propios; la fixture no aporta tests heredados."""

    def _con_revision(self, veredicto, commit_revision, commit_recibo=SHA_NUEVO):
        datos = self._datos()
        datos["commit"] = commit_recibo
        datos["revision"] = {"veredicto": veredicto, "commit": commit_revision,
                             "por": PM, "motivo": "", "fecha": "2026-11-29T00:00:00+00:00"}
        self._recibo(datos)

    def _faltantes(self):
        return revision.faltantes(str(self.root), PR)

    def test_criterio1_misma_fusion_no_falta(self):
        self._con_revision("ok", SHA)
        with mock.patch.object(fila_merge, "misma_fusion", return_value=True) as doble:
            self.assertEqual(self._faltantes(), [])
        doble.assert_called_once_with(str(self.project), SHA, SHA_NUEVO)

    def test_criterio2_arbol_distinto_si_falta(self):
        self._con_revision("ok", SHA)
        with mock.patch.object(fila_merge, "misma_fusion", return_value=False) as doble:
            self.assertEqual(self._faltantes(), [PEDIDO])
        doble.assert_called_once_with(str(self.project), SHA, SHA_NUEVO)

    def test_criterio3_devuelve_nunca_hereda(self):
        self._con_revision("devuelve", SHA)
        with mock.patch.object(fila_merge, "misma_fusion", return_value=True) as doble:
            self.assertEqual(self._faltantes(), [PEDIDO])
        doble.assert_not_called()

    def test_criterio4_vigente_no_llama_a_misma_fusion(self):
        self._con_revision("ok", SHA, commit_recibo=SHA)
        with mock.patch.object(fila_merge, "misma_fusion",
                               side_effect=AssertionError("no debía llamarse")) as doble:
            self.assertEqual(self._faltantes(), [])
        doble.assert_not_called()


if __name__ == "__main__":
    unittest.main()
