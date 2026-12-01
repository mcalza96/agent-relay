"""PANEL-APROBACIONES-EMPATE: dos aprobaciones con el mismo sello no tumban el panel.

El 2026-11-28 `relay panel` cayó con TypeError en `Pulso.en_curso`: ordenaba
tuplas (t, evento) y, con dos t iguales, comparaba los dicts. Con dobles.
"""
from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import observe.pulse as pulso  # noqa: E402


class EmpateTest(unittest.TestCase):
    def test_aprobaciones_del_mismo_instante_listan_ambas_prs(self):
        p = object.__new__(pulso.Pulso)
        p.ahora_ts = 1_800_000_100.0
        p._abiertas, p._pedidos, p._por_lanzar, p._lanzamientos = [], [], [], {}
        p._atascos = {"buzones": [], "lineas_quietas": []}
        t = 1_800_000_000.0
        p._aprobaciones = [(t, {"pr": 2, "por": "PO"}), (t, {"pr": 1, "por": "PO"})]
        filas = p.en_curso()
        self.assertEqual(sorted(f["pr"] for f in filas), [1, 2])


if __name__ == "__main__":
    unittest.main()
