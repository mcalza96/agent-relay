"""APROBAR-CON-PREVIEW · la firma sin UI registra el preview en el mismo comando.

Tres candados con dobles: ni gh ni suites ni subprocesos reales. El registro
del preview vacío corre por el `register_preview` verdadero (solo se dobla la
observación del PR); así el test comprueba el camino, no una copia de la lógica.
"""
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import approvals as aprobaciones  # noqa: E402
from worktree import register as dw_registro  # noqa: E402
import cli.dev_worktree as dev_worktree  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CANDADO_GLOBAL = True
PR = 7
PID = "MAR--PM-x--001"
SHA = "a" * 40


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
        self.directorio = str(base / ".scrum-worktrees" / "app" / PID)
        (self.root / ".lanzar" / "log").write_text(json.dumps(
            {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
             "base": "0" * 40, "gestion": str(self.gestion),
             "directory": self.directorio, "session": "ses-mar"}) + "\n",
            encoding="utf-8")
        # La firma ahora encola: sin este doble, `encolar` suelta un drenador
        # real que escribe en el temporal mientras el fixture lo retira.
        despierta = patch.object(gate_cola, "_despertar", lambda g: None)
        despierta.start()
        self.addCleanup(despierta.stop)

    def _receipt(self, *, preview="__ausente__", linea=None):
        datos = {"id": PID, "project": str(self.project), "branch": f"dev/{PID}",
                 "base": "0" * 40, "gestion": str(self.gestion),
                 "directory": self.directorio, "session": "ses-mar",
                 "pr": PR, "pr_head": SHA, "status": "delivered"}
        if preview != "__ausente__":
            datos["preview"] = preview
        if linea is not None:
            datos["linea"] = linea
        path = self.root / ".lanzar" / f"{PID}.delivery"
        path.write_text(json.dumps(datos), encoding="utf-8")
        worktree_fixture.revisar_ok(self.root, PID, SHA)
        return path

    def _firmar(self, buzon="claude", **kw):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            return aprobaciones.aprobar(str(self.root), PR, SHA, **kw)


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class AprobarConPreviewTest(Base):
    def test_sin_flag_el_aviso_de_olvido_sigue_saliendo_igual(self):
        recibo = self._receipt(linea="linea-x")
        enviados = []
        with patch.object(subprocess, "check_output",
                          side_effect=AssertionError("sin preview no se lanza merge")), \
                patch.object(inbox, "send",
                             side_effect=lambda r, to, fr, txt: enviados.append((to, txt)) or "M-1"):
            fila = self._firmar()
        self.assertEqual(sorted(to for to, _ in enviados), ["claude"])
        for _, txt in enviados:
            self.assertTrue(txt.startswith("[encargo]"))
            self.assertIn("registrar-preview", txt)
            self.assertIn("--linea linea-x --sin-preview", txt)
        self.assertIn("--linea linea-x --sin-preview", fila["aviso_preview"])
        self.assertNotIn("preview", json.loads(recibo.read_text(encoding="utf-8")))

    def test_preview_real_no_se_pisa_con_el_flag(self):
        real = {"pid": 1234, "port": 3106, "sha": SHA, "cwd": self.directorio}
        recibo = self._receipt(preview=real)
        antes = recibo.read_bytes()
        with patch.object(dw_registro, "_preview_pr", return_value={"pr_head": SHA}), \
                patch.object(subprocess, "check_output",
                             side_effect=AssertionError("con preview real no se mergea")), \
                patch.object(inbox, "send", side_effect=AssertionError("no se avisa")):
            with self.assertRaisesRegex(ValueError, "preview"):
                self._firmar(sin_preview=True)
        self.assertEqual(recibo.read_bytes(), antes)
        self.assertFalse((self.gestion / ".sesiones/aprobaciones.jsonl").exists())

    def test_cli_aprobar_acepta_y_pasa_el_flag(self):
        import contextlib
        import io
        with patch.object(aprobaciones, "aprobar", return_value={"pr": PR}) as aprobar, \
                contextlib.redirect_stdout(io.StringIO()):
            codigo = dev_worktree.main(["aprobar", str(self.root), "--pr", str(PR),
                                        "--sha", SHA, "--sin-preview"])
        self.assertEqual(codigo, 0)
        aprobar.assert_called_once_with(str(self.root), PR, SHA, None, None, sin_preview=True)


if __name__ == "__main__":
    unittest.main()
