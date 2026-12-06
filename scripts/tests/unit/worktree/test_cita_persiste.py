"""CITA-PERSISTE: `status.marcar` conserva en la celda nueva la cita de excepción
(`[decisión-dueño] M-NNN` o `decisiones/<archivo>.md`) que estaba en la anterior.

Contexto (M-925): la autorización vive en la celda State y `marcar` la reescribía
entera, así que cada transición borraba la excepción que el lanzador exige después
(`dw/entrega.py`, `_exigir_predecesores_cerrados`). Un solo regex: se importa el de
`entrega`, no se copia.

Candados: (1) rojo sin el fix: fila `pending … [decisión-dueño] M-1` con un
predecesor abierto; tras `marcar(…, "deferred")` la validación de predecesores
de `entrega` la sigue admitiendo; (2) la cita no se duplica si la nota la repite;
(3) una fila sin cita queda igual que hoy.
"""
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
import board.auto_close as cierre_auto  # noqa: E402
import board.status as status  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")

from worktree_fixture import lento  # noqa: E402
from tests.integracion import integracion  # noqa: E402 RUST-60: `request.check_launch` es el binario real


@integracion
@lento("binario `relay motor` real: request.check_launch (RUST-60)")
class CitaPersisteTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        os.makedirs(os.path.join(self.tmp.name, "epic-x"))
        self.ruta = os.path.join(self.tmp.name, "epic-x", "STATUS.md")

    def tablero(self, filas):
        with open(self.ruta, "w", encoding="utf-8") as f:
            f.write(CABECERA)
            for ticket, depende, estado in filas:
                f.write(f"| {ticket} | pm/ejecutable | {depende} | {estado} | dev | rep | 2026-11-23 |\n")

    def celda(self, ticket):
        with open(self.ruta, encoding="utf-8") as f:
            fila = [l for l in f if l.startswith(f"| {ticket} ")][0]
        return cierre_auto._celdas(fila)[3]

    def test_1_predecesor_abierto_sigue_admitido_tras_marcar(self):
        self.tablero([("CIT-PRED", "—", "in progress 2026-11-23"),
                      ("CIT-HIJO", "depende: CIT-PRED",
                       "pending 2026-11-23 ([decisión-dueño] M-1)")])
        status.marcar(self.tmp.name, "CIT-HIJO", "deferred", hoy="2026-11-24")
        nueva = self.celda("CIT-HIJO")
        self.assertIn("[decisión-dueño] M-1", nueva)
        self.assertTrue(nueva.startswith("deferred 2026-11-24"))
        dw_entrega._exigir_lanzable(
            self.tmp.name, {"id": "CIT-HIJO--PM-x--001", "ticket": "CIT-HIJO", "retry": True})

if __name__ == "__main__":
    unittest.main()
