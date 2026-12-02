"""TOPE-WORKER: el tope del worker paralelo no corta una suite lenta pero sana.

2026-12-02: con 300 s el worker 0 de la suite completa (260-330 s en carga) se
mataba como «colgado» y todo merge quedaba «sin resultados». El tope del worker
debe quedar bajo el del gate (que corta el cuelgue real) y holgado sobre la suite.
"""
import importlib.util
import unittest
from pathlib import Path

import core.thresholds as umbrales

ADAPTER = Path(__file__).resolve().parents[3] / "adapters" / "gate" / "python_parallel.py"


class TopeWorkerTest(unittest.TestCase):
    def test_tope_del_worker_bajo_el_gate_y_holgado(self):
        spec = importlib.util.spec_from_file_location("python_parallel_tope", ADAPTER)
        modulo = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(modulo)
        tope_gate = umbrales.POR_DEFECTO["gate_tope_s"]
        self.assertLess(modulo.TOPE_WORKER_S, tope_gate)
        self.assertGreaterEqual(modulo.TOPE_WORKER_S, 600)


if __name__ == "__main__":
    unittest.main()
