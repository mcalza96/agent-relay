"""Candados de SUITE-PARALELA-EN-GATE: el reparto vive en el adapter.

Los tests puros no lanzan procesos; el candado 1 (mismo conteo y mismos fallos
con `--workers 1` y `--workers 3`) está marcado de integración porque corre un
árbol de muestra en intérpretes nuevos.
"""
# El candado nuevo recorre `scripts/` para comprobar que ningún módulo del
# núcleo importa unittest para repartir: el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

import json
import os
import re
import subprocess
import sys
import tempfile
from unittest import mock
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

RAIZ = Path(__file__).resolve().parents[4]

from integracion import integracion
from worktree_fixture import lento
import launcher.load as carga
import python_parallel as nucleo
import indice_arbol  # noqa: E402 — SUITE-RAPIDA-A: índice único del árbol real

ADAPTER = RAIZ / "adapters" / "gate" / "python_unittest.py"
DW = RAIZ / "scripts" / "tests" / "test_dw_cierre.py"


class _CasoA(unittest.TestCase):
    # Fixtures del reparto: no son casos, por eso no llevan el prefijo `test`.
    def caso_uno(self):
        pass


class _CasoB(unittest.TestCase):
    def caso_dos(self):
        pass


def _casos_de_junit(ruta):
    raiz = ET.parse(ruta).getroot()
    return [(c.get("classname"), c.get("name"), float(c.get("time", 0) or 0),
             c.find("failure") is not None or c.find("error") is not None)
            for c in raiz.iter("testcase")]


class RepartoTest(unittest.TestCase):
    def test_cola_ordena_pesado_primero_y_es_determinista(self):
        unidades = [("a", 9.0), ("b", 7.0), ("c", 5.0), ("d", 3.0), ("e", 1.0)]
        orden = nucleo._orden_cola(unidades)
        self.assertEqual(orden, nucleo._orden_cola(unidades))
        self.assertEqual(sorted(orden), ["a", "b", "c", "d", "e"])
        pesos = dict(unidades)
        self.assertEqual(orden, sorted(orden, key=lambda x: -pesos[x]))

    def test_el_modulo_gigante_se_ofrece_por_clase(self):
        casos = [_CasoA("caso_uno"), _CasoB("caso_dos")]
        por_modulo = nucleo._unidades(casos)
        modulos = list(por_modulo)
        self.assertEqual(len(modulos), 1)
        self.assertEqual(sorted(por_modulo[modulos[0]]), ["_CasoA", "_CasoB"])

    def test_medianas_usan_solo_la_ventana(self):
        with tempfile.TemporaryDirectory(prefix="suite-medianas-") as temporal:
            ruta = Path(temporal) / "duraciones-tests.jsonl"
            filas = [{"id": "m.C::t", "ms": ms} for ms in (1, 2, 3, 4, 5, 100)]
            ruta.write_text("".join(json.dumps(f) + "\n" for f in filas), encoding="utf-8")
            self.assertEqual(nucleo._medianas_duraciones(str(ruta)), {"m.C::t": 4.0})

    def test_juntar_junit_suma_casos_y_fallos(self):
        def parcial(ruta, nombre, con_fallo):
            caso = ('<testcase name="t" classname="' + nombre + '" time="0.2">'
                    + ('<failure message="roto"/>' if con_fallo else '') + '</testcase>')
            Path(ruta).write_text('<testsuite tests="1" failures="1" errors="0" skipped="0">'
                                  + caso + '</testsuite>', encoding="utf-8")
        with tempfile.TemporaryDirectory(prefix="suite-junit-") as temporal:
            base = Path(temporal)
            parcial(base / "a.xml", "A", False)
            parcial(base / "b.xml", "B", True)
            destino = base / "junit.xml"
            self.assertEqual(nucleo._juntar_junit([base / "a.xml", base / "b.xml"], str(destino)),
                             (2, 1, 0))
            self.assertEqual([(c.get("classname"), c.get("name"))
                              for c in ET.parse(destino).iter("testcase")],
                             [("A", "t"), ("B", "t")])

    def test_sumar_presupuestos_no_pierde_modulos(self):
        lineas = [
            "[presupuesto-unitario] 2 unitarios sobre 0.5 s: modA.Case.test (0.6 s)",
            "[presupuesto-unitario] 1 unitarios sobre 0.5 s: modB.Case.test (0.7 s)",
            "[presupuesto-globales] 7.0 s de 10.0 s",
            "[presupuesto-globales] 5.0 s de 10.0 s",
            "[presupuesto-procesos] top 10 tests por procesos (4): modA.Case.test (2)",
            "[presupuesto-procesos] top 10 tests por procesos (3): modB.Case.test (1)",
        ]
        salida = "\n".join(nucleo._sumar_presupuestos(lineas))
        self.assertIn("[presupuesto-unitario] 3 unitarios sobre 0.5 s:", salida)
        for modulo in ("modA.Case.test", "modB.Case.test"):
            self.assertIn(modulo, salida)
        self.assertIn("[presupuesto-globales] 12.0 s de 10.0 s", salida)
        self.assertIn("[presupuesto-procesos] top 10 tests por procesos (7)", salida)

    def test_dev_worktree_ya_no_paraleliza_el_modulo(self):
        fuente = DW.read_text(encoding="utf-8")
        self.assertNotIn("_SuiteParalela", fuente)
        self.assertNotIn("def load_tests(", fuente)


class FronteraNucleoTest(unittest.TestCase):
    def test_scripts_no_reparte_unittest(self):
        # SUITE-PARALELA-AL-ADAPTER: el reparto vive en adapters/gate/python_parallel.py;
        # en el núcleo solo queda el comando que da N.
        # SUITE-RAPIDA-A: los AST salen del índice único (mismo conjunto y
        # mismo criterio que el rglob + parse directos).
        import ast
        hallados = []
        for ruta in indice_arbol.rutas_py():
            if "tests" in ruta.relative_to(RAIZ).parts:
                continue
            arbol = indice_arbol.arbol_de(ruta)
            if any((isinstance(n, ast.Import)
                    and any(a.name.split(".")[0] == "unittest" for a in n.names))
                   or (isinstance(n, ast.ImportFrom)
                       and (n.module or "").split(".")[0] == "unittest")
                   for n in ast.walk(arbol)):
                hallados.append(str(ruta.relative_to(RAIZ)))
        self.assertEqual(hallados, [],
                         "scripts/ no debe importar unittest para repartir: " + ", ".join(hallados))


class CargaWorkersTest(unittest.TestCase):
    def test_workers_es_min_4_y_p_cores_libres(self):
        # GATE-N-FIJO (OK del dueño 2026-11-29): la fila es en serie; la carga
        # 1m incluye al gate anterior recién terminado y no debe restarse.
        self.assertEqual(carga.workers(nucleos=4, carga={"carga_1m": 3.9}), 4)
        self.assertEqual(carga.workers(nucleos=8, carga={"carga_1m": 0.0}), 4)

    def test_workers_es_4_si_el_unico_trabajo_corriendo_es_el_que_pregunta(self):
        with mock.patch.object(carga, "_suites", return_value=1):
            self.assertEqual(carga.workers("/tmp/x/inbox", nucleos=8,
                                           carga={"carga_1m": 0.0}), 4)

    def test_workers_no_resta_la_carga_al_tope(self):
        self.assertEqual(carga.workers(nucleos=4, carga={"carga_1m": 4.0}), 4)


@integracion
class SuiteParalelaEnGateTest(unittest.TestCase):
    """Candado 1: mismo conteo y mismos fallos en serie y en paralelo."""

    def _arbol(self, base):
        tests = Path(base) / "tests"
        tests.mkdir()
        # El mismo chokepoint de presupuesto de scripts/tests/__init__.py, en
        # miniatura: cada intérprete emite su línea al salir y el adapter debe
        # sumarlas sin perder módulos.
        (tests / "__init__.py").write_text(
            "import atexit, time, unittest\n"
            "_lentos = []\n"
            "_run = unittest.TestCase.run\n"
            "def _cronometrado(self, result=None):\n"
            "    inicio = time.monotonic()\n"
            "    try:\n"
            "        return _run(self, result)\n"
            "    finally:\n"
            "        seg = time.monotonic() - inicio\n"
            "        if seg > 0.5:\n"
            "            _lentos.append((self.id(), round(seg, 1)))\n"
            "unittest.TestCase.run = _cronometrado\n"
            "@atexit.register\n"
            "def _resumen():\n"
            "    if _lentos:\n"
            "        print('[presupuesto-unitario] %d unitarios sobre 0.5 s: ' % len(_lentos)\n"
            "              + ', '.join('%s (%s s)' % par for par in _lentos), flush=True)\n",
            encoding="utf-8")
        for modulo in ("test_mod_a", "test_mod_b", "test_mod_c"):
            fallo = ("    def test_falla(self):\n        self.fail('fallo plantado')\n"
                     if modulo == "test_mod_b" else "")
            (tests / f"{modulo}.py").write_text(
                "import time\nimport unittest\n\n"
                f"class Caso{modulo[-1].upper()}(unittest.TestCase):\n"
                "    def test_rapido(self):\n"
                "        self.assertTrue(True)\n"
                f"{fallo}"
                "    def test_lento(self):\n"
                "        time.sleep(0.6)\n"
                "        self.assertTrue(True)\n",
                encoding="utf-8")
        return tests

    def _correr(self, workers, junit, tests, *nombres):
        pedidos = list(nombres) or ["discover", "-s", str(tests)]
        entorno = dict(os.environ, PYTHONPATH=str(tests)) if nombres else None
        return subprocess.run(
            [sys.executable, str(ADAPTER), "correr", "--junit", str(junit),
             "--workers", str(workers), "--", *pedidos],
            cwd=str(RAIZ), capture_output=True, text=True, timeout=180, env=entorno)

    @lento("dos corridas con intérpretes reales sobre un árbol de muestra con fallo plantado")
    def test_mismo_conteo_y_fallos_con_1_y_3_workers(self):
        with tempfile.TemporaryDirectory(prefix="suite-paralela-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            junit1, junit3 = base / "uno.xml", base / "tres.xml"
            serie = self._correr(1, junit1, tests)
            paralelo = self._correr(3, junit3, tests)
            self.assertEqual(serie.returncode, 1, serie.stdout + serie.stderr)
            self.assertEqual(paralelo.returncode, 1, paralelo.stdout + paralelo.stderr)
            casos_serie, casos_paralelo = _casos_de_junit(junit1), _casos_de_junit(junit3)
            self.assertEqual(len(casos_serie), 7)
            self.assertEqual(len(casos_serie), len(casos_paralelo))
            fallos = lambda casos: sorted(c[1] for c in casos if c[3])
            self.assertEqual(fallos(casos_serie), fallos(casos_paralelo))
            self.assertEqual(fallos(casos_paralelo), ["test_falla"])
            # Candado de duraciones del viejo `_SuiteParalela`, ahora en el JUnit del adapter.
            lentos = [c[2] for c in casos_paralelo if c[1] == "test_lento"]
            self.assertEqual(len(lentos), 3)
            self.assertTrue(all(s > 0.2 for s in lentos), lentos)
            # Candado 2 en la corrida real: ningún módulo se pierde al sumar.
            self.assertIn("[presupuesto-unitario]", paralelo.stdout)
            for modulo in ("test_mod_a", "test_mod_b", "test_mod_c"):
                self.assertIn(modulo, paralelo.stdout)

    @lento("dos corridas con intérpretes reales: la entrega pasa nombres de módulo, no discover")
    def test_nombres_de_modulo_corren_igual_con_1_y_3_workers(self):
        # PARALELO-CON-MODULOS (G-1646/G-1647): la entrega reescribe `discover`
        # por nombres de módulo con PYTHONPATH; en paralelo corría 0 tests.
        with tempfile.TemporaryDirectory(prefix="suite-paralela-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            corridas = {}
            for workers in (1, 3):
                junit = base / f"nombres-{workers}.xml"
                proc = self._correr(workers, junit, tests, "test_mod_a", "test_mod_b")
                self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
                corridas[workers] = _casos_de_junit(junit)
            self.assertEqual(len(corridas[1]), 5)
            self.assertEqual(len(corridas[3]), len(corridas[1]))

    @lento("una corrida con intérpretes reales sobre un árbol de muestra")
    def test_con_nombres_el_paquete_de_tests_se_importa_antes_que_sus_modulos(self):
        # PARALELO-PAQUETE (G-1657..1659): con nombres, el padre cargaba los
        # módulos sin el __init__ del paquete (el chokepoint que fija el núcleo)
        # y un sys.path ensuciado por otro test resolvía `harness` al adapter.
        with tempfile.TemporaryDirectory(prefix="suite-paralela-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            init = tests / "__init__.py"
            init.write_text(init.read_text() + "import os\nos.environ['CHOKEPOINT_PAQUETE'] = '1'\n")
            (tests / "test_mod_exige.py").write_text(
                "import os, unittest\n"
                "if os.environ.get('CHOKEPOINT_PAQUETE') != '1':\n"
                "    raise ImportError('el paquete de tests no se importó antes')\n"
                "class ExigeTest(unittest.TestCase):\n"
                "    def test_ok(self):\n"
                "        pass\n")
            junit = base / "exige.xml"
            proc = self._correr(2, junit, tests, "test_mod_exige")
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertEqual(len(_casos_de_junit(junit)), 1)


@integracion
class ColaComunEnGateTest(unittest.TestCase):
    """Criterio 2: 3 lentos y 12 rápidos con 2 workers sobre un árbol real.

    La cola común reparte al terminar cada trabajo: ningún caso se pierde ni
    se repite, ambos workers trabajan y la horquilla baja del tope de 15 s.
    """

    def _arbol(self, base):
        tests = Path(base) / "tests"
        tests.mkdir()
        (tests / "__init__.py").write_text("", encoding="utf-8")
        for i in range(3):
            (tests / f"test_lento_{i}.py").write_text(
                "import time\nimport unittest\n\n"
                f"class Lento{i}(unittest.TestCase):\n"
                "    def test_lento(self):\n"
                "        time.sleep(1.0)\n"
                "        self.assertTrue(True)\n", encoding="utf-8")
        for i in range(4):
            cuerpo = ["import unittest", "", f"class Rapido{i}(unittest.TestCase):"]
            for j in range(3):
                cuerpo += [f"    def test_rapido_{j}(self):",
                           "        self.assertTrue(True)"]
            (tests / f"test_rapido_{i}.py").write_text(
                "\n".join(cuerpo) + "\n", encoding="utf-8")
        return tests

    def _correr(self, workers, junit, tests):
        # El gate corre dentro de un worker y hereda DW_PARALELO_ACTIVO y la
        # marca en PATH; `python_unittest` resuelve entonces --workers a 1 y
        # la corrida hija sale en serie, sin líneas `[paralelo] worker`.
        # El hijo de esta prueba sí debe arrancar los N intérpretes: se le
        # quitan las marcas de anidamiento (igual que
        # `test_gate_log_con_traza.GateLogConTrazaTest._correr`).
        entorno = dict(os.environ)
        entorno.pop("DW_PARALELO_ACTIVO", None)
        entorno["PATH"] = os.pathsep.join(
            parte for parte in entorno.get("PATH", "").split(os.pathsep)
            if parte and parte != nucleo._MARCA_PARALELO)
        return subprocess.run(
            [sys.executable, str(ADAPTER), "correr", "--junit", str(junit),
             "--workers", str(workers), "--", "discover", "-s", str(tests)],
            cwd=str(RAIZ), capture_output=True, text=True, timeout=180, env=entorno)

    @lento("cola común sobre un árbol real: 3 lentos y 12 rápidos con 2 workers")
    def test_tres_lentos_y_rapidos_sin_perder_ni_repetir(self):
        with tempfile.TemporaryDirectory(prefix="cola-comun-") as temporal:
            base = Path(temporal)
            tests = self._arbol(base)
            junit1, junit2 = base / "uno.xml", base / "dos.xml"
            serie = self._correr(1, junit1, tests)
            paralelo = self._correr(2, junit2, tests)
            self.assertEqual(serie.returncode, 0, serie.stdout + serie.stderr)
            self.assertEqual(paralelo.returncode, 0, paralelo.stdout + paralelo.stderr)
            ids = lambda ruta: sorted((c[0], c[1]) for c in _casos_de_junit(ruta))
            self.assertEqual(len(ids(junit1)), 15)
            self.assertEqual(ids(junit1), ids(junit2))
            tiempos, trabajos, lineas = [], [], [l for l in paralelo.stdout.splitlines()
                                                if l.startswith("[paralelo] worker ")]
            self.assertEqual(len(lineas), 2)
            for linea in lineas:
                hallado = re.match(r"^\[paralelo\] worker \d+: ([0-9.]+) s, "
                                   r"suma de duraciones [0-9.]+ s, (\d+) trabajos$",
                                   linea)
                self.assertIsNotNone(hallado, linea)
                tiempos.append(float(hallado.group(1)))
                trabajos.append(int(hallado.group(2)))
            self.assertTrue(all(t > 0 for t in trabajos), lineas)
            self.assertEqual(sum(trabajos), 7)
            self.assertLess(max(tiempos) - min(tiempos), 15.0)


if __name__ == "__main__":
    unittest.main()
