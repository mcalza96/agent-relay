"""FIRMA-CON-CANDADOS-OK · aviso y autorización antes de la firma, con dobles.

Sin git, gh, suites ni subprocesos reales: reales son `register_pr`, `aprobar`,
`candados_ok_vigente`, `linea_aviso_pr`, `ruteo.enviar` y los recibos.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import approvals as aprobaciones  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: aprobar/candados deciden en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: aprobar/candados deciden en el binario real

CANDADO_GLOBAL = True
PR = 7
PID = "FCCK--PM-x--001"
HEAD = "a" * 40
PM = "PM-x"
BORRADO = (HEAD, "scripts/tests/unit/worktree/test_x.py", "self.assertTrue(viejo)")
MOTIVO = "OK del dueño M-1: el assert se reemplaza por el del nombre nuevo"


class Base(unittest.TestCase):
    def setUp(self):
        worktree_fixture.sin_precheck(self)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        self.entry = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                      "base": "0" * 40, "gestion": str(self.gestion), "pm": PM,
                      "directory": str(base / PID), "session": "ses-fcck"}
        (self.root / ".lanzar" / "log").write_text(
            json.dumps(self.entry) + "\n", encoding="utf-8")
        self._receipt()

    def _receipt(self):
        path = self.root / ".lanzar" / f"{PID}.delivery"
        path.write_text(json.dumps(dict(self.entry, status="delivered")), encoding="utf-8")
        return path

    def _recibo(self):
        return json.loads((self.root / ".lanzar" / f"{PID}.delivery").read_text())




@integracion  # RUST-61: aprobar (request.approve) decide en el binario real
@lento("firma de la PR en el binario relay")
class FirmaConMotivoTest(Base):
    def test_aprobar_fija_head_y_el_merge_hereda_el_motivo(self):
        datos = self._recibo()
        datos.update(pr=PR, pr_head=HEAD)
        (self.root / ".lanzar" / f"{PID}.delivery").write_text(json.dumps(datos), encoding="utf-8")
        recibido = {}

        def encolar(entry, **kw):
            recibido.update(kw)
            return {"estado": "merge-encolado", "gate_pedido": "G-1"}

        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "tecnica"}), \
             patch.object(aprobaciones, "_identidad", return_value={"tecnica"}), \
             patch.object(aprobaciones, "_sesion_firma", return_value=None), \
             patch.object(aprobaciones, "merge_si_cumple", return_value=None), \
             patch.object(aprobaciones, "encolar_merge", side_effect=encolar):
            fila = aprobaciones.aprobar(str(self.root), PR, HEAD, candados_ok=MOTIVO)
        recibo = self._recibo()
        self.assertEqual(fila["pr"], PR)
        self.assertEqual(recibo["candados_ok"], MOTIVO)
        self.assertEqual(recibo["candados_ok_head"], HEAD)
        self.assertEqual(aprobaciones.candados_ok_vigente(str(self.root), PR, None, HEAD), MOTIVO)

        def capturar(*args, **kw):
            recibido.update(kw)
            return {"id": "G-1"}

        with patch("gate.queue.encolar", side_effect=capturar):
            aprobaciones.encolar_merge(
                {"project": str(self.project), "ticket": PID}, root=str(self.root),
                candados_ok=None, head=HEAD, pr=PR)
        self.assertEqual(recibido["candados_ok"], MOTIVO)


if __name__ == "__main__":
    unittest.main()
