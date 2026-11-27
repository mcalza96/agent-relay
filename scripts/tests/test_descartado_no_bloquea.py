"""DESCARTADO-NO-BLOQUEA: un pedido descartado no frena el relanzamiento de su ticket.

`descartar --detener` corta la sesión a mitad de turno y el puerto la sigue viendo
«ocupada» (M-4349, LINEA-DERIVADA 2026-11-26). Rojo sin el fix: `lanzar` rechazaba
«con dev vivo». Sin recibo terminal, la sesión ocupada sigue bloqueando como hoy.
"""
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

from integracion import integracion


HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import inbox  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402

PID = "CAL-99--PM-calidad--20261126214936-1"


@integracion
@lento("lanzar real sobre un repo git del fixture")
class DescartadoNoBloqueaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        worktree_fixture.registrar_pms(self.root, "PM-calidad")
        self.project = self.tmp.name
        worktree_fixture.init_desde_plantilla(self.project)
        self.addCleanup(self.tmp.cleanup)
        self.addCleanup(worktree_fixture.cleanup, self.project)
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"id": PID, "ticket": "CAL-99", "session": "ses-muerto",
                                "ts": "2026-11-26T21:49:36-03:00"}) + "\n")
        self.prompt = os.path.join(self.tmp.name, "prompt.md")
        with open(self.prompt, "w", encoding="utf-8") as f:
            f.write("TO: dev CAL-99\nhola")

    def lanzar(self):
        with mock.patch.object(inbox, "_estado_puerto", return_value="ocupada"):
            return inbox.lanzar(self.root, "PM-calidad", "CAL-99", self.prompt,
                                project=self.project)

    def recibo(self, status):
        with open(os.path.join(self.root, ".lanzar", PID + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": PID, "status": status}, f)

    def test_descartado_con_sesion_ocupada_relanza(self):
        self.recibo("descartado")
        self.assertNotEqual(self.lanzar(), PID)

    def test_sin_recibo_terminal_la_sesion_ocupada_sigue_bloqueando(self):
        self.recibo("delivered")
        with self.assertRaises(ValueError) as ctx:
            self.lanzar()
        self.assertIn("con dev vivo ses-muerto", str(ctx.exception))


if __name__ == "__main__":
    unittest.main()
