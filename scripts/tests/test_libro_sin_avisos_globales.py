"""LIBRO-SIN-AVISOS-GLOBALES: la fila del libro no copia la lista global de avisos de tiempo.

El 2026-11-28 `gates.jsonl` pesaba 111 MB y 108 eran `avisos`: cada gate copiaba
los ~530 avisos de `frontera.avisos_tiempo`, que juzgan el historial global.
"""
from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from dw import fallos  # noqa: E402
from dw import gate as dw_gate  # noqa: E402


def tiempo(i):
    return f"test_m.C.test_{i}: mediana 1{i} ms en 5 corridas sobre 10 ms"


class ParaLibroTest(unittest.TestCase):
    def test_lista_global_queda_acotada_con_resumen(self):
        avisos = ["flaky: 1"] + [tiempo(i) for i in range(530)]
        r = fallos.para_libro(avisos)
        self.assertEqual(len(r), 1 + fallos.LIBRO_AVISOS_TIEMPO + 1)
        self.assertEqual(r[0], "flaky: 1")
        self.assertIn("520 avisos de tiempo más (530 en total", r[-1])

    def test_pocos_avisos_quedan_intactos(self):
        avisos = ["gate sin reporte de tests: declara junit"] + [tiempo(i) for i in range(3)]
        self.assertEqual(fallos.para_libro(avisos), avisos)

    def test_vacio_y_none(self):
        self.assertEqual(fallos.para_libro([]), [])
        self.assertIsNone(fallos.para_libro(None))

    def test_el_gate_escribe_la_version_acotada(self):
        fuente = Path(dw_gate.__file__).read_text(encoding="utf-8")
        self.assertNotIn('fila["avisos"] = avisos', fuente)
        self.assertEqual(fuente.count('fila["avisos"] = para_libro(avisos)'), 2)


if __name__ == "__main__":
    unittest.main()
