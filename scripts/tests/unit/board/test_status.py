"""Candados de `scripts/status.py marcar`: solo decisiones a mano se escriben.

Los estados derivados (`pending`, `in progress`, `reported`, `closed`) se
rechazan con un mensaje que lo explica; los calcula `estado_derivado`.
"""
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = os.path.dirname(__file__)
import board.auto_close as cierre_auto  # noqa: E402
import board.status as status
from tests.integracion import integracion  # noqa: E402 RUST-70: `status` decide en el binario real
import worktree_fixture  # noqa: E402 RUST-70: `status` decide en el binario real  # noqa: E402

CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n"


@integracion  # RUST-70: llega al binario `relay status` (D-329)
@worktree_fixture.lento("binario `relay status` real (RUST-70)")
class MarcarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.tmp.name})
        env.start()
        self.addCleanup(env.stop)
        os.makedirs(os.path.join(self.tmp.name, "epic-x"))
        self.ruta = os.path.join(self.tmp.name, "epic-x", "STATUS.md")

    def tablero(self, *estados):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA + "".join(f"| TMP-{i} mapeo | solo lectura | — | {e} | — | — | 2026-11-01 |\n"
                                       for i, e in enumerate(estados, 1)))

    def estado(self, n):
        with open(self.ruta, encoding="utf-8") as f:
            fila = [l for l in f if l.startswith(f"| TMP-{n} ")][0]
        celdas = cierre_auto._celdas(fila)
        return celdas[3], celdas[6]

    def test_cli_sale_con_2_y_explica(self):
        self.tablero("reported")
        self.assertEqual(status.main(["marcar", self.tmp.name, "TMP-1", "closed"]), 2)
        self.assertEqual(status.main(["marcar", self.tmp.name, "TMP-1", "returned", "--nota", "M-9"]), 0)
        self.assertTrue(self.estado(1)[0].startswith("returned "))


if __name__ == "__main__":
    unittest.main()
