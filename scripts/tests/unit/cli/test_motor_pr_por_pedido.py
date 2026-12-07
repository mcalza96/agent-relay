"""MOTOR-PR-POR-PEDIDO: una PR por pedido por defecto; la línea solo si se declara.

Candados unitarios (dobles para git/gh). El registro por pedido del motor vive
en Rust: `relay-engine/tests/motor_reglas.rs`.
"""
import glob
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import messaging.mailbox as inbox  # noqa: E402
import messaging.launch_queue as launch_queue  # noqa: E402
import board.launchable as lanzables  # noqa: E402
from unittest.mock import patch  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

SHA = "a" * 40
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class LanzarLineaTest(unittest.TestCase):
    """`inbox.lanzar` no abre línea por defecto; la toma del ticket si la declara."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        self.project = os.path.join(self.tmp.name, "app")
        os.makedirs(self.root)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"id": "ses-x", "harness": "opencode"}}, f)
        os.makedirs(self.project)
        with open(str(config_local(self.project)), "w", encoding="utf-8") as f:
            f.write(f'gestion = "{self.gestion}"\n')
        os.makedirs(os.path.join(self.gestion, "epic-X", "tickets"))
        with open(os.path.join(self.gestion, "epic-X", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS X\n\n" + CABECERA)
        self.prompt = os.path.join(self.tmp.name, "prompt.md")
        with open(self.prompt, "w", encoding="utf-8") as f:
            f.write("TO: dev-T-1\nhaz T-1\n")
        self.addCleanup(patch.stopall)

    def _ticket(self, cuerpo):
        with open(os.path.join(self.gestion, "epic-X", "tickets", "T-1.md"),
                  "w", encoding="utf-8") as f:
            f.write("# T-1\n\n" + cuerpo)

    def _pedido(self):
        rutas = glob.glob(os.path.join(self.root, ".lanzar", "*.json"))
        self.assertEqual(len(rutas), 1, rutas)
        with open(rutas[0], encoding="utf-8") as f:
            return json.load(f)

    def _limpia(self):
        # El chequeo LINEA-CIERRE-LIMPIO va al binario (relay-request::lineas_limpia).
        return patch.object(launch_queue, "_linea_limpia")

    def test_ticket_sin_linea_declarada_no_entra_a_linea(self):
        self._ticket("## Files\n\n- `scripts/a.py`\n")
        with self._limpia() as limpia:
            inbox.lanzar(self.root, "PM-x", "T-1", self.prompt, project=self.project)
        self.assertNotIn("linea", self._pedido())
        limpia.assert_not_called()

    def test_ticket_con_linea_declarada_la_usa(self):
        self._ticket("**Línea:** x\n\n## Files\n\n- `scripts/a.py`\n")
        os.makedirs(os.path.join(self.root, ".lineas"))
        with open(os.path.join(self.root, ".lineas", "x.json"), "w", encoding="utf-8") as f:
            json.dump({"linea": "x", "pm": "PM-x", "project": self.project,
                       "branch": "pm/x", "status": "open"}, f)
        with self._limpia() as limpia:
            inbox.lanzar(self.root, "PM-x", "T-1", self.prompt, project=self.project)
        self.assertEqual(self._pedido()["linea"], "x")
        limpia.assert_called_once_with(self.root, "x")


@integracion
@lento('lanzables va al binario real (el gather no tiene doble unitario)')
class SolapeSinLineaTest(unittest.TestCase):
    """Un pedido vivo sin línea bloquea sus Files hasta cerrarse."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"id": "ses-x", "harness": "opencode"}}, f)
        os.makedirs(os.path.join(self.gestion, "epic-X", "tickets"))
        with open(os.path.join(self.gestion, "epic-X", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS X\n\n" + CABECERA
                    + "| T1 algo | pm/x | - | in progress 2026-11-28 | dev | rep | 2026-11-28 |\n"
                    + "| T2 algo | pm/x | - | pending 2026-11-28 | - | rep | 2026-11-28 |\n")
        for ticket in ("T1", "T2"):
            with open(os.path.join(self.gestion, "epic-X", "tickets", ticket + ".md"),
                      "w", encoding="utf-8") as f:
                f.write(f"# {ticket}\n\n## Files\n\n- `scripts/x.py`\n")
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"id": "ped-t1", "pm": "PM-x", "ticket": "T1",
                                "session": "ses-t1", "status": "pending"}) + "\n")
        with open(os.path.join(self.root, ".lanzar", "ped-t1.delivery"),
                  "w", encoding="utf-8") as f:
            json.dump({"id": "ped-t1", "ticket": "T1", "status": "delivered",
                       "commit": SHA, "project": os.path.join(self.tmp.name, "app")}, f)
        self.addCleanup(patch.stopall)

    def test_solape_entre_pedidos_sin_linea_espera(self):
        with patch("wakeup.wake_loop.puede_lanzar", return_value=(True, "")):
            filas = {f["ticket"]: f for f in lanzables.lanzables(self.gestion)}
        self.assertIsNone(lanzables._linea_ticket(self.gestion, "T1"))
        self.assertIsNone(filas["T2"]["linea"])
        self.assertEqual(filas["T2"]["motivo"], "espera a T1")


class DoctrinaTest(unittest.TestCase):
    def test_doctrina_sin_obligatoria(self):
        ruta = Path(__file__).resolve().parents[4] / "references" / "file-mode.md"
        texto = ruta.read_text(encoding="utf-8")
        titulo = next(l for l in texto.splitlines() if l.startswith("## Línea"))
        self.assertNotIn("(obligatoria)", titulo)


if __name__ == "__main__":
    unittest.main()
