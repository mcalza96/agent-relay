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

    def test_2_nota_que_repite_la_cita_no_la_duplica(self):
        self.tablero([("CIT-DUP", "—", "pending 2026-11-23 ([decisión-dueño] M-7)")])
        status.marcar(self.tmp.name, "CIT-DUP", "deferred",
                       "[decisión-dueño] M-7 avanza", hoy="2026-11-24")
        nueva = self.celda("CIT-DUP")
        self.assertEqual(nueva.count("[decisión-dueño] M-7"), 1)
        self.assertEqual(nueva, "deferred 2026-11-24 ([decisión-dueño] M-7 avanza)")

    def test_3_fila_sin_cita_queda_igual_que_hoy(self):
        self.tablero([("CIT-LISA", "—", "pending 2026-11-23")])
        status.marcar(self.tmp.name, "CIT-LISA", "deferred", hoy="2026-11-24")
        self.assertEqual(self.celda("CIT-LISA"), "deferred 2026-11-24")
        self.tablero([("CIT-NOTA", "—", "pending 2026-11-23")])
        status.marcar(self.tmp.name, "CIT-NOTA", "deferred", "avanza", hoy="2026-11-24")
        self.assertEqual(self.celda("CIT-NOTA"), "deferred 2026-11-24 (avanza)")

    def test_4_cita_decisiones_tambien_persiste_y_tope_sigue_rechazando(self):
        self.tablero([("CIT-DOC", "—", "pending 2026-11-23 (ver decisiones/plan-x.md)")])
        status.marcar(self.tmp.name, "CIT-DOC", "deferred", hoy="2026-11-24")
        self.assertIn("decisiones/plan-x.md", self.celda("CIT-DOC"))
        larga = "x" * 195
        self.tablero([("CIT-TOPE", "—", "pending 2026-11-23 ([decisión-dueño] M-1)")])
        with self.assertRaisesRegex(ValueError, "máximo 200"):
            status.marcar(self.tmp.name, "CIT-TOPE", "deferred", larga,
                           hoy="2026-11-24")
        self.assertIn("[decisión-dueño] M-1", self.celda("CIT-TOPE"))

    def test_5_m1_anterior_mas_m10_en_nota_ambas_sobreviven(self):
        self.tablero([("CIT-SUB", "—", "pending 2026-11-23 ([decisión-dueño] M-1)")])
        status.marcar(self.tmp.name, "CIT-SUB", "deferred",
                       "[decisión-dueño] M-10", hoy="2026-11-24")
        nueva = self.celda("CIT-SUB")
        self.assertIn("[decisión-dueño] M-1", nueva)
        self.assertIn("[decisión-dueño] M-10", nueva)
        # Matches completos con el regex canónico: M-1 es subcadena de M-10,
        # así que el `assertIn` sobre el string no muerde en R1 (M-958/M-960).
        # Estas líneas nuevas sí exigen ambas citas como matches completos.
        # (Las dos anteriores se conservan tal cual: borrar aserciones dispara
        # el candado FOCUS-DESPERTAR.)
        citas = [m.group(0) for m in status._EXCEPCION_RE.finditer(nueva)]
        self.assertIn("[decisión-dueño] M-1", citas)
        self.assertIn("[decisión-dueño] M-10", citas)


if __name__ == "__main__":
    unittest.main()
