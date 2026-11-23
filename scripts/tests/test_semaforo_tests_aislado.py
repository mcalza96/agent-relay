"""SEMAFORO-TESTS: los tests nunca piden cupo del semáforo real de la máquina.

Candados de la regla 4:
- rojo sin el fix: con el semáforo "real" lleno (pids vivos ajenos y
  `tempfile.gettempdir` doblado para no tocar el de la máquina), `con_cupo`
  —el chokepoint de register_pr -> _rojo_sin_fix -> _correr_en_temporal— no
  duerme. Sin el fix duerme hasta el tope de 900 s; `time.sleep` se dobla para
  fallar en el acto, sin dormir ni interferir con otros gates del host.
- estructural: `_directorio()` dentro de cualquier test difiere del real.
- liberación: al salir, la suite completa suelta el cupo del directorio donde
  lo tomó; ningún `cupo-N` queda huérfano.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)

import tests  # noqa: F401,E402 -- ejecuta scripts/tests/__init__.py (lógica única)
import suite_semaforo as sem  # noqa: E402


class AislamientoSemaforoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def test_con_cupo_no_espera_al_semáforo_real_lleno(self):
        base = Path(self.tmp.name)
        falso_real = base / "suites-semaforo"
        for indice in range(sem.TOPE_SUITES):
            cupo = falso_real / f"cupo-{indice}"
            cupo.mkdir(parents=True)
            (cupo / "pid").write_text(str(os.getppid()))
        self.assertNotEqual(os.environ.get(sem.DIR_ENV), str(falso_real))
        with patch.object(sem.tempfile, "gettempdir", return_value=str(base)), \
             patch.object(sem.time, "sleep",
                          side_effect=AssertionError("durmió esperando un cupo real")):
            with sem.con_cupo() as espera:
                self.assertGreaterEqual(espera, 0.0)
                self.assertEqual(sem._directorio(), os.environ.get(sem.DIR_ENV))

    def test_directorio_de_tests_no_es_el_de_la_maquina(self):
        real = os.path.join(tempfile.gettempdir(), "suites-semaforo")
        directorio = sem._directorio()
        self.assertNotEqual(directorio, real)
        self.assertEqual(os.environ.get(sem.DIR_ENV), directorio)
        self.assertTrue(os.path.isdir(directorio))

    def test_soltar_reclamo_libera_el_directorio_de_origen(self):
        origen = Path(self.tmp.name) / "origen"
        origen.mkdir()
        otro = Path(self.tmp.name) / "otro"
        otro.mkdir()
        with patch.dict(os.environ, {sem.DIR_ENV: str(origen)}):
            modo, indice, _ = sem.reclamar_para_suite(
                ["unittest", "discover", "-s", "scripts/tests"], {})
            self.assertEqual(modo, "nuevo")
            try:
                self.assertTrue((origen / f"cupo-{indice}").is_dir())
                # El guard tomó el cupo en `origen`; el cambio de directorio
                # simula el aislamiento posterior de __init__.py.
                with patch.dict(os.environ, {sem.DIR_ENV: str(otro)}):
                    sem.soltar_reclamo()
            finally:
                if any(d == str(origen) for (_, _, d) in sem._PILA):
                    sem.soltar_reclamo()
            self.assertFalse(list(origen.glob("cupo-*")),
                             "el cupo del directorio de origen quedó huérfano")


if __name__ == "__main__":
    unittest.main()
