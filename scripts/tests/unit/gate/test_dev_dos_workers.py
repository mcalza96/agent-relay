"""DEV-DOS-WORKERS-CARGA (owner 2026-12-05): outside the gate queue, load above the CPUs caps a run at 2 workers."""
import importlib.util
import os
import unittest
from pathlib import Path
from unittest import mock

_RUTA = Path(__file__).resolve().parents[4] / "adapters" / "gate" / "python_parallel.py"
_spec = importlib.util.spec_from_file_location("python_parallel_dos_workers", _RUTA)
paralela = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(paralela)


class DevDosWorkersTest(unittest.TestCase):
    def _n(self, carga, en_gate):
        env = {"GATE_COLA_TURNO_HIJO": "1"} if en_gate else {}
        with mock.patch.dict(os.environ, env), \
             mock.patch.object(os, "getloadavg", return_value=(carga, 0, 0)), \
             mock.patch.object(os, "cpu_count", return_value=10), \
             mock.patch.object(paralela, "correr", side_effect=lambda r, j, n: n):
            if not en_gate: os.environ.pop("GATE_COLA_TURNO_HIJO", None)
            return paralela.main(["--junit", "/x/j.xml", "--workers", "4", "--", "a.py"])

    def test_dev_under_load_runs_two(self):
        self.assertEqual(self._n(25.0, en_gate=False), 2)

    def test_dev_with_normal_load_keeps_four(self):
        self.assertEqual(self._n(5.0, en_gate=False), 4)

    def test_gate_keeps_four_under_load(self):
        self.assertEqual(self._n(25.0, en_gate=True), 4)


if __name__ == "__main__":
    unittest.main()
