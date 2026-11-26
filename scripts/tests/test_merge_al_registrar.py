"""MERGE-AL-REGISTRAR · la firma que llega antes del registro también mergea.

Tres candados con dobles: ni git, gh, suites ni subprocesos reales. Reales son
`aprobar`, `merge_si_cumple`, `register_pr`/`completar`, `exigir` y los recibos.
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))  # noqa: E402
from dw import aprobaciones  # noqa: E402
from dw import registro as dw_registro  # noqa: E402

CANDADO_GLOBAL = True
PR = 7
PID = "MAR--PM-x--001"
HEAD = "a" * 40


class Base(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        directorio = str(base / ".scrum-worktrees" / "app" / PID)
        self.entry = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                      "base": "0" * 40, "gestion": str(self.gestion),
                      "directory": directorio, "session": "ses-mar"}
        (self.root / ".lanzar" / "log").write_text(
            json.dumps(self.entry) + "\n", encoding="utf-8")
        self._receipt()

    def _receipt(self):
        """Entrega pendiente, aún sin `pr`: registrar-pr todavía no corrió."""
        path = self.root / ".lanzar" / f"{PID}.delivery"
        path.write_text(json.dumps(dict(self.entry, status="delivered")), encoding="utf-8")
        return path

    def _firmar(self, buzon):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            return aprobaciones.aprobar(str(self.root), PR, HEAD)

    def _dobles_gate(self):
        """Registrar-pr real hasta `completar`, sin red, git, suite ni cola."""
        observado = {"pr": PR, "pr_head": HEAD, "pr_repo": "owner/app",
                     "pr_branch": self.entry["branch"]}
        return [
            patch.object(dw_registro, "_entry", return_value=self.entry),
            patch.object(dw_registro, "_pr_registration", return_value=observado),
            patch.object(dw_registro, "git", return_value=""),
            patch.object(dw_registro, "_traer_revision", return_value=None),
            patch.object(dw_registro, "_exigir_adapters_en_files", return_value=False),
            patch.object(dw_registro, "_rechazo_congela", return_value=None),
            patch.object(dw_registro, "_exigir_files_en_diff_de_pr", return_value=None),
            patch.object(dw_registro, "_exigir_frontera", return_value=None),
            patch.object(dw_registro, "_ancestor", return_value=True),
            patch.object(dw_registro, "_solapado_con_otro_pr", return_value=None),
            patch.object(dw_registro, "_rojo_sin_fix", return_value=None),
            patch.object(dw_registro, "_gate_reutilizado",
                         return_value={"resultado": "cache", "sha": HEAD}),
            patch.object(dw_registro, "_registrar_gate", return_value=None),
            patch("pr_watch.pull_identity", return_value=observado),
            patch("despliegue.cupo", return_value=0),
            patch("despliegue.aviso", return_value=None),
            patch.object(dw_registro, "_avisar_pr_al_po", return_value=None),
        ]

    def _registrar(self):
        with contextlib.ExitStack() as pila:
            for parche in self._dobles_gate():
                pila.enter_context(parche)
            return dw_registro.register_pr(str(self.root), PID, PR, HEAD)


class MergeAlRegistrarTest(Base):
    def test_firma_antes_de_registrar_mergea_una_sola_vez(self):
        # Rojo sin el fix: `aprobar` no ve pedidos y nadie reevaluaba después.
        with patch.object(aprobaciones, "_mergear_en_proceso_nuevo",
                          return_value={"status": "closed"}) as mergear:
            self._firmar("PO")
            self._firmar("claude")
            mergear.assert_not_called()
            self._registrar()
        mergear.assert_called_once_with(str(self.root), PR, HEAD, None)

    def test_registro_antes_de_firma_mergea_una_sola_vez(self):
        with patch.object(aprobaciones, "_mergear_en_proceso_nuevo",
                          return_value={"status": "closed"}) as mergear:
            self._registrar()
            mergear.assert_not_called()
            self._firmar("PO")
            self._firmar("claude")
        mergear.assert_called_once_with(str(self.root), PR, HEAD, None)

    def test_sin_firma_completa_registrar_no_mergea(self):
        with patch.object(aprobaciones, "_mergear_en_proceso_nuevo",
                          return_value={"status": "closed"}) as mergear:
            self._firmar("PO")
            self._registrar()
        mergear.assert_not_called()

    def test_registrar_no_duplica_el_aviso_si_falla_el_merge(self):
        # registrar-pr ya envió «PR listo»: un fallo del merge al registrar no
        # debe mandar un segundo mensaje al PO (test_dev_worktree contaba 2).
        self._firmar("PO")
        self._firmar("claude")
        path = self.root / ".lanzar" / f"{PID}.delivery"
        datos = json.loads(path.read_text(encoding="utf-8"))
        datos["pr"] = PR
        path.write_text(json.dumps(datos), encoding="utf-8")
        with patch.object(aprobaciones, "_mergear_en_proceso_nuevo",
                          side_effect=RuntimeError("boom")), \
             patch.object(aprobaciones, "_aviso_merge_fallido",
                          wraps=aprobaciones._aviso_merge_fallido) as aviso:
            resultado = aprobaciones.merge_si_cumple(
                str(self.root), PR, HEAD, avisar=False)
        aviso.assert_not_called()
        self.assertEqual(resultado["estado"], "bloqueo")
        self.assertIn("[bloqueo]", resultado["aviso"])

    def test_aprobar_si_avisa_cuando_falla_el_merge(self):
        # La vía de la firma conserva su aviso: el cambio solo silencia registrar-pr.
        path = self.root / ".lanzar" / f"{PID}.delivery"
        datos = json.loads(path.read_text(encoding="utf-8"))
        datos["pr"] = PR
        path.write_text(json.dumps(datos), encoding="utf-8")
        with patch.object(aprobaciones, "_mergear_en_proceso_nuevo",
                          side_effect=RuntimeError("boom")), \
             patch.object(aprobaciones, "_aviso_merge_fallido",
                          wraps=aprobaciones._aviso_merge_fallido) as aviso:
            self._firmar("PO")
            self._firmar("claude")
        aviso.assert_called_once()


if __name__ == "__main__":
    unittest.main()
