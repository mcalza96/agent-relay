"""GATE-LOG-CON-TRAZA: el gate en paralelo vuelca al log la traza del JUnit.

Los cinco casos reutilizan el árbol de muestra y el `_correr` de
`test_suite_paralela.SuiteParalelaEnGateTest`: no se abre canal nuevo desde el
worker, la única fuente es el JUnit agregado que lee el padre.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

RAIZ = Path(__file__).resolve().parents[2]
for _ruta in (str(RAIZ), str(RAIZ / "scripts"), str(Path(__file__).resolve().parent),
              str(RAIZ / "adapters" / "gate")):
    if _ruta not in sys.path:
        sys.path.insert(0, _ruta)

from integracion import integracion
from worktree_fixture import lento
import python_parallel as nucleo
from integration.gate import test_suite_paralela

ADAPTER = RAIZ / "adapters" / "gate" / "python_unittest.py"


@integracion
class GateLogConTrazaTest(unittest.TestCase):
    _arbol = test_suite_paralela.SuiteParalelaEnGateTest._arbol

    def _correr(self, workers, junit, tests, *nombres):
        # El gate corre dentro de un worker y hereda DW_PARALELO_ACTIVO y la
        # marca en PATH; `python_unittest` resuelve entonces --workers a 1 y la
        # rama paralela nunca corre. El hijo de esta prueba sí debe arrancar los
        # N intérpretes: se le quitan las marcas de anidamiento. El worker real
        # recibe DW_PARALELO_ACTIVO de `python_parallel.correr`, así el caso 5
        # sigue cubriendo el worker caído.
        entorno = dict(os.environ)
        entorno.pop("DW_PARALELO_ACTIVO", None)
        entorno["PATH"] = os.pathsep.join(
            parte for parte in entorno.get("PATH", "").split(os.pathsep)
            if parte and parte != nucleo._MARCA_PARALELO)
        pedidos = list(nombres) or ["discover", "-s", str(tests)]
        if nombres:
            entorno["PYTHONPATH"] = str(tests)
        return subprocess.run(
            [sys.executable, str(ADAPTER), "correr", "--junit", str(junit),
             "--workers", str(workers), "--", *pedidos],
            cwd=str(RAIZ), capture_output=True, text=True, timeout=180, env=entorno)

    def _sin_fallo(self, tests):
        ruta = tests / "test_mod_b.py"
        ruta.write_text(ruta.read_text().replace(
            "    def test_falla(self):\n        self.fail('fallo plantado')\n", ""),
            encoding="utf-8")

    def _con_fallos(self, tests, n):
        self._sin_fallo(tests)
        bloques = "".join(
            f"    def test_falla_{i:02d}(self):\n        self.fail('fallo {i:02d}')\n"
            for i in range(n))
        (tests / "test_mod_fallos.py").write_text(
            "import unittest\n\nclass CasoFallos(unittest.TestCase):\n" + bloques,
            encoding="utf-8")

    @lento("corrida real con intérpretes: el fallo plantado debe traer su traza al stdout")
    def test_1_fallo_imprime_traza(self):
        with tempfile.TemporaryDirectory(prefix="gate-traza-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            proc = self._correr(2, base / "junit.xml", tests)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertIn("FAIL: test_falla (test_mod_b.CasoB)", proc.stdout)
            self.assertIn("Traceback (most recent call last):", proc.stdout)
            self.assertIn("fallo plantado", proc.stdout)
            self.assertLess(proc.stdout.index("FAIL:"),
                            proc.stdout.index("[presupuesto-"))

    @lento("corrida real con intérpretes: el error plantado debe traer su traza al stdout")
    def test_2_error_imprime_traza(self):
        with tempfile.TemporaryDirectory(prefix="gate-traza-error-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            (tests / "test_mod_error.py").write_text(
                "import unittest\n\n"
                "class CasoError(unittest.TestCase):\n"
                "    def test_explota(self):\n"
                "        raise RuntimeError('error plantado')\n",
                encoding="utf-8")
            proc = self._correr(2, base / "junit.xml", tests)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertIn("ERROR: test_explota (test_mod_error.CasoError)", proc.stdout)
            self.assertIn("RuntimeError: error plantado", proc.stdout)

    @lento("corrida real con intérpretes: con todo verde la salida no cambia")
    def test_3_verde_sin_bloques_de_traza(self):
        with tempfile.TemporaryDirectory(prefix="gate-traza-verde-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            self._sin_fallo(tests)
            proc = self._correr(2, base / "junit.xml", tests)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertIn("[paralelo]", proc.stdout)
            self.assertIn("[presupuesto-", proc.stdout)
            self.assertNotIn("FAIL:", proc.stdout)
            self.assertNotIn("ERROR:", proc.stdout)
            lineas = [linea for linea in proc.stdout.splitlines() if linea.strip()]
            self.assertTrue(all(linea.startswith(("[paralelo]", "[presupuesto-"))
                                for linea in lineas), proc.stdout)

    @lento("corrida real con intérpretes: 25 fallos se cortan en 20 bloques")
    def test_4_tope_de_bloques_y_trazas(self):
        with tempfile.TemporaryDirectory(prefix="gate-traza-tope-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            self._con_fallos(tests, 25)
            proc = self._correr(2, base / "junit.xml", tests)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertEqual(proc.stdout.count("FAIL:"), 20)
            self.assertIn("[paralelo] 5 fallos más; detalle en ", proc.stdout)
            self.assertIn("junit.xml", proc.stdout)

    @lento("corrida real con intérpretes: worker caído debe traer la cola de su log")
    def test_5_worker_caido_incluye_cola(self):
        with tempfile.TemporaryDirectory(prefix="gate-traza-caido-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            init = tests / "__init__.py"
            init.write_text(init.read_text() +
                "\nimport os\n"
                "if os.environ.get('DW_PARALELO_ACTIVO'):\n"
                "    print('MARCA-COLA-WORKER', flush=True)\n"
                "    os._exit(3)\n", encoding="utf-8")
            proc = self._correr(2, base / "junit.xml", tests)
            self.assertNotEqual(proc.returncode, 0, proc.stdout)
            mensaje = proc.stdout + proc.stderr
            self.assertIn("worker 0 falló (3)", mensaje)
            self.assertIn("MARCA-COLA-WORKER", mensaje)


if __name__ == "__main__":
    unittest.main()
