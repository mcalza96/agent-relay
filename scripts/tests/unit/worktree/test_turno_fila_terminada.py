"""TURNO-FILA-TERMINADA · una fila de adelante ya terminada no hace rearmar sobre su base vieja.

Caso del 2026-11-30: G-2209 tenía delante a G-2202, rojo, armado sobre M0,
y main ya estaba en M1. `turno_fila(pedido, M1)` devolvía M0, así que
`mergear_cadena` rearmaba sobre M0, el push fallaba, volvía a M1 y otra vez
recibía M0. Fueron 28 min en bucle. Solo `turno_fila` y `mergear_cadena`
son reales; git, gh y las suites son dobles.
"""
import tempfile
import unittest
from unittest import mock

from worktree import close as dw_cierre; from gate import merge_row as fila_merge  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import core.config as modulo_gestion  # noqa: E402


def _cola(gestion):
    gate_cola._escribir(gestion, [
        {"id": "G-1", "tipo": "merge", "estado": "rojo", "base": "M0",
         "fusion": "F1(M0+h1)", "encolado_ts": 1, "seq": 1},
        {"id": "G-2", "tipo": "merge", "estado": "corriendo", "encolado_ts": 2, "seq": 2},
    ])


class TurnoFilaTerminadaTest(unittest.TestCase):

    def test_1_fila_roja_terminada_ajena_a_la_base_no_rearma(self):
        with tempfile.TemporaryDirectory(prefix="turno-term-") as gestion:
            _cola(gestion)
            pedido = {"id": "G-2", "project": "proyecto"}
            with mock.patch.object(modulo_gestion, "raiz_gestion", return_value=gestion):
                self.assertIsNone(dw_cierre.turno_fila(pedido, "M1"))
                # Armada sobre la F roja de adelante, sí se rearma sobre su base.
                self.assertEqual(dw_cierre.turno_fila(pedido, "F1(M0+h1)"), "M0")

    def test_2_mergear_cadena_empuja_sobre_main_actual_sin_bucle(self):
        with tempfile.TemporaryDirectory(prefix="turno-cadena-") as gestion:
            _cola(gestion)
            pedido = {"id": "G-2", "project": "proyecto"}
            main = {"sha": "M1"}
            empujes = []

            def fusion(project, base, head, number, vista):
                return f"F({base}+{head})"

            def empujar(project, f, base):
                empujes.append(f)
                if len(empujes) > 4:  # sin el arreglo el bucle no termina: falla, no cuelga
                    raise AssertionError(f"bucle de rearmado: {empujes}")
                if base != main["sha"]:
                    raise fila_merge.MainAvanzo("main avanzó")
                main["sha"] = f

            with mock.patch.object(modulo_gestion, "raiz_gestion", return_value=gestion), \
                 mock.patch.object(fila_merge, "fusion", side_effect=fusion), \
                 mock.patch.object(fila_merge, "empujar", side_effect=empujar), \
                 mock.patch.object(fila_merge, "traer_main", side_effect=lambda p: main["sha"]), \
                 mock.patch.object(fila_merge, "candado", side_effect=lambda p: mock.MagicMock()):
                empujados, rojos = dw_cierre.mergear_cadena(
                    "proyecto", [(9, "h9", {"headRefOid": "h9"})],
                    _puerta=lambda f, b, n: None,
                    _vista=lambda p, n: {"headRefOid": "h9"},
                    _base=dw_cierre.turno_fila(pedido),
                    _listo=lambda base: dw_cierre.turno_fila(pedido, base))
            self.assertEqual(rojos, {})
            self.assertEqual(empujados, [(9, "F(M1+h9)")])
            # TURNO-ROJO-A-MAIN: la fila roja de adelante no deja base; el primer
            # intento ya va sobre main actual, sin rearmado ni bucle.
            self.assertEqual(empujes, ["F(M1+h9)"])


if __name__ == "__main__":
    unittest.main()
