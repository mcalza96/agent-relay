"""ESTRUCTURA-TESTS-BASE: el gate, el reparto y los afectados bajo subcarpetas.

Cinco candados, todos en proceso (sin lanzar procesos reales): el descubrimiento
se hace con el `_suite` del adapter sobre un árbol temporal y la selección con
un doble de `git`. El sexto test fija que las reglas T y la clave de duraciones
siguen siendo la ruta, con un archivo en subcarpeta; `frontera.py` no se toca.

Esta es también la casa de los candados `Movidos.test_<paquete>` que sumará cada
ESTRUCTURA-TESTS-<PAQUETE>, para no compartir `test_estructura.py` con los cortes.
"""
import contextlib
import io
import json
import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

RAIZ = Path(__file__).resolve().parents[2]
SCRIPTS = RAIZ / "scripts"
TESTS = SCRIPTS / "tests"
for _ruta in (str(RAIZ), str(SCRIPTS), str(TESTS), str(RAIZ / "adapters" / "gate")):
    if _ruta not in sys.path:
        sys.path.insert(0, _ruta)

import python_unittest  # noqa: E402
import python_parallel as nucleo  # noqa: E402
from dw import contrato  # noqa: E402
import frontera  # noqa: E402


def _aplanar(suite):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            yield from _aplanar(item)
        else:
            yield item


def _git_doble(arbol, cambiado):
    """Doble de `git`: `diff`, `ls-tree` y un solo `cat-file --batch`."""
    procesos = []

    def falso_run(cmd, **kw):
        procesos.append(cmd)
        args = cmd[3:]
        if args[:2] == ["diff", "--name-only"]:
            return SimpleNamespace(returncode=0, stdout=cambiado, stderr="")
        if args[:3] == ["ls-tree", "-r", "--name-only"]:
            return SimpleNamespace(returncode=0, stdout="\n".join(arbol) + "\n", stderr="")
        if args[:2] == ["cat-file", "--batch"]:
            salida = bytearray()
            for linea in kw["input"].decode().splitlines():
                dato = arbol.get(linea.split(":", 1)[1])
                if dato is None:
                    salida += b"falta missing\n"
                else:
                    contenido = dato.encode()
                    salida += b"abc blob " + str(len(contenido)).encode() + b"\n" + contenido + b"\n"
            return SimpleNamespace(returncode=0, stdout=bytes(salida), stderr=b"")
        raise AssertionError(args)

    return falso_run, procesos


class DescubreTest(unittest.TestCase):
    """Candado 1: `discover -s scripts/tests` baja a unit/ e integration/."""

    def _arbol(self, base):
        tests = base / "scripts" / "tests"
        tests.mkdir(parents=True)
        (tests / "__init__.py").write_text("", encoding="utf-8")
        # Los __init__.py son los del checkout: sobre main no existen y el
        # candado queda rojo por la falta real del artefacto.
        for paquete in ("unit", "integration"):
            fuente = TESTS / paquete / "__init__.py"
            self.assertTrue(fuente.is_file(), f"falta {fuente}")
            destino = tests / paquete
            destino.mkdir(parents=True)
            shutil.copy(fuente, destino / "__init__.py")
            sub = destino / "core"
            sub.mkdir()
            (sub / "__init__.py").write_text("", encoding="utf-8")
        nucleo = base / "scripts" / "core"
        nucleo.mkdir(parents=True)
        (nucleo / "__init__.py").write_text('VALOR = "nucleo"\n', encoding="utf-8")
        (tests / "unit" / "core" / "test_a.py").write_text(
            "import unittest\nimport core\n\n"
            "class A(unittest.TestCase):\n"
            "    def test_x(self):\n"
            "        self.assertEqual(core.VALOR, 'nucleo')\n", encoding="utf-8")
        (tests / "integration" / "core" / "test_b.py").write_text(
            "import unittest\nimport core\n\n"
            "class B(unittest.TestCase):\n"
            "    def test_y(self):\n"
            "        self.assertEqual(core.VALOR, 'nucleo')\n", encoding="utf-8")
        return tests

    def test_unit_e_integration(self):
        nombres = ("core", "unit", "integration", "unit.core", "integration.core",
                   "unit.core.test_a", "integration.core.test_b", "tests")
        camino = list(sys.path)
        previos = {n: sys.modules.get(n) for n in nombres}
        try:
            with tempfile.TemporaryDirectory(prefix="subcarpetas-descubre-") as tmp:
                base = Path(tmp)
                tests = self._arbol(base)
                for nombre in nombres:
                    sys.modules.pop(nombre, None)
                suite, banderas = python_unittest._suite(["discover", "-s", str(tests)])
                self.assertEqual(banderas, [])
                self.assertEqual(sorted(c.id() for c in _aplanar(suite)),
                                 ["integration.core.test_b.B.test_y",
                                  "unit.core.test_a.A.test_x"])
                resultado = unittest.TextTestRunner(stream=io.StringIO()).run(suite)
                self.assertEqual(resultado.testsRun, 2)
                self.assertTrue(resultado.wasSuccessful(),
                                str(resultado.failures) + str(resultado.errors))
                self.assertEqual(sys.modules["core"].VALOR, "nucleo")
                self.assertEqual(Path(sys.modules["core"].__file__).parent.resolve(),
                                 (base / "scripts" / "core").resolve())
        finally:
            sys.path[:] = camino
            for nombre, valor in previos.items():
                if valor is None:
                    sys.modules.pop(nombre, None)
                else:
                    sys.modules[nombre] = valor


class RepartoTest(unittest.TestCase):
    """Candados 2 y 3: módulo completo en subcarpeta; raíz idéntica a hoy."""

    @staticmethod
    def _caso(id_test):
        caso = unittest.TestCase("id")
        caso.id = lambda: id_test
        return caso

    def test_una_unidad_por_modulo(self):
        casos = [self._caso("unit.core.test_a.Caso.test_x"),
                 self._caso("unit.core.test_a.Caso.test_y"),
                 self._caso("unit.core.test_b.Caso.test_z")]
        por_modulo = nucleo._unidades(casos)
        self.assertEqual(sorted(por_modulo), ["unit.core.test_a", "unit.core.test_b"])
        self.assertEqual([sum(len(casos) for casos in clases.values())
                          for _, clases in sorted(por_modulo.items())], [2, 1])

    def test_raiz_igual_que_hoy(self):
        casos = [self._caso("test_a.Caso.test_x"),
                 self._caso("test_a.Caso.test_y"),
                 self._caso("test_b.Caso.test_z")]
        por_modulo = nucleo._unidades(casos)
        # El reparto de hoy: primer segmento del id. Con todo en la raíz, el
        # módulo completo y el primer segmento son el mismo nombre.
        self.assertEqual(sorted(por_modulo),
                         sorted({c.id().split(".", 1)[0] for c in casos}))
        self.assertEqual(sorted(por_modulo), ["test_a", "test_b"])
        self.assertEqual([sum(len(casos) for casos in clases.values())
                          for _, clases in sorted(por_modulo.items())], [2, 1])


class AfectadosTest(unittest.TestCase):
    """Candado 4: `afectados` recorre subcarpetas y devuelve el nombre con puntos."""

    def test_selecciona_en_subcarpeta(self):
        arbol = {
            "scripts/core.py": "VALOR = 1\n",
            "scripts/tests/__init__.py": "",
            "scripts/tests/unit/__init__.py": "",
            "scripts/tests/unit/core/__init__.py": "",
            "scripts/tests/unit/core/test_a.py": "import core\n",
            "scripts/tests/test_raiz.py": "import unittest\n",
        }
        falso_run, _ = _git_doble(arbol, "scripts/core.py\n")
        with patch.object(python_unittest.subprocess, "run", side_effect=falso_run), \
             patch.object(python_unittest, "_compartidos", return_value=set()):
            elegidos, motivo = python_unittest._modulos_afectados(
                "p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        self.assertEqual(elegidos, ["unit.core.test_a"])

        # `--dir` convierte ese nombre con puntos en la ruta de la subcarpeta.
        with patch.object(python_unittest, "_modulos_afectados", return_value=(elegidos, None)), \
             patch.object(python_unittest, "_correr", return_value=0) as correr, \
             contextlib.redirect_stdout(io.StringIO()) as salida:
            codigo = python_unittest._afectados(
                ["--junit", "j.xml", "--base", "b", "--head", "h", "--dir", "scripts/tests"])
        self.assertEqual(codigo, 0)
        self.assertIn("[afectados] unit.core.test_a", salida.getvalue())
        self.assertEqual(correr.call_args.args[0][-1],
                         os.path.join("scripts/tests", "unit", "core", "test_a.py"))


class GlobTest(unittest.TestCase):
    """Candado 5: `tests_glob` cubre la raíz y las subcarpetas."""

    def test_tests_glob_cubre_subcarpetas(self):
        for ruta in ("scripts/tests/test_raiz.py",
                     "scripts/tests/unit/core/test_a.py",
                     "scripts/tests/integration/core/test_b.py"):
            self.assertTrue(contrato.es_test(str(RAIZ), ruta), ruta)
        self.assertFalse(contrato.es_test(str(RAIZ), "scripts/tests/fixtures/helper.py"))


class ClaveRutaTest(unittest.TestCase):
    """Las T y las duraciones siguen claveadas por ruta, aunque esté en subcarpeta."""

    def test_la_clave_sigue_siendo_la_ruta(self):
        id_lento = "scripts/tests/unit/core/test_a.py::Caso.test_lento"
        with tempfile.TemporaryDirectory(prefix="subcarpetas-duraciones-") as tmp:
            ruta = Path(tmp) / "duraciones-tests.jsonl"
            ruta.write_text("".join(json.dumps({"id": id_lento, "ms": ms}) + "\n"
                                    for ms in (20, 30, 40, 50, 60)), encoding="utf-8")
            historial = frontera.historial_duraciones(ruta)
            self.assertEqual(len(historial[id_lento]), 5)
            self.assertEqual(frontera.violaciones_tiempo(historial),
                             {("T4", "scripts/tests/unit/core/test_a.py", "Caso.test_lento")})
            self.assertEqual(frontera.violaciones_tiempo(historial, lentos={id_lento}), set())
        linea = f"T4 {id_lento}  # TESTS\n"
        self.assertEqual(frontera.parse_deuda(linea),
                         {("T4", "scripts/tests/unit/core/test_a.py", "Caso.test_lento"): "TESTS"})
        self.assertEqual(frontera.formatear_deuda(frontera.parse_deuda(linea)), linea)


class Movidos(unittest.TestCase):
    """ESTRUCTURA-TESTS-DIST: ningún test de `dist` queda en la raíz."""

    def test_dist(self):
        nombres = (
            "test_cosecha_sin_hueco", "test_dist_bin", "test_entradas_del_repo",
            "test_focus_despertar", "test_fondo_solo_skill",
            "test_frontera_cero_enganche", "test_gate_presets",
            "test_gate_proceso_estable", "test_install", "test_lanzar_base_al_dia",
            "test_modo_autohospedado", "test_publicar", "test_skill_al_dia",
            "test_skill_sigue_main", "test_update",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )

    def test_harness(self):
        nombres = (
            "test_barrido_instalado", "test_guard_puerto", "test_guard_diferencial",
            "test_harness_contrato", "test_install_sin_perder_buzon",
            "test_lanzar_harness_nombre", "test_status_solo_statuspy",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )

    def test_core(self):
        """ESTRUCTURA-TESTS-CORE: ningún test de `core` queda en la raíz."""
        nombres = (
            "test_config_huerfana", "test_config_tomllib", "test_focus",
            "test_fondo_path", "test_gate_fail_fast", "test_guard",
            "test_junit_tabla", "test_pid_zombie", "test_protocolo_tests",
            "test_reanclar_por_cola", "test_registro_sin_temporales",
            "test_registros_arranque", "test_suite_sin_gestion_real",
            "test_sync_reglas", "test_turno_trabado",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )

    def test_sweep(self):
        """ESTRUCTURA-TESTS-SWEEP: ningún test de `sweep` queda en la raíz."""
        nombres = (
            "test_archivo_cobertura", "test_avisos_cortos", "test_barrido_maquina",
            "test_barrido_nucleo", "test_checkout_al_dia", "test_consumidor_cwd_neutro",
            "test_dev_inactivo", "test_dream_ve_liberadas", "test_estado_una_derivacion",
            "test_fondo_plist_al_dia", "test_fondo_unico", "test_gate_resultado_unico",
            "test_gate_worker_vivo", "test_gestion_commiteada", "test_harness_fresco",
            "test_lanzador_en_fondo", "test_linea_cierre_limpio", "test_linea_derivada",
            "test_log_fondo_rota", "test_mcp_huerfanos", "test_poda_lanzar",
            "test_puerto_adapters", "test_rama_en_worktree", "test_reap_identidad",
            "test_stale_pg_root", "test_stale_worktrees", "test_status_sincronizado",
            "test_status_un_recorrido", "test_tests_sin_home_real", "test_turno_trabado_b",
            "test_vigia_memoria", "test_vigilar_puerto", "test_worktrees_terminales",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )

    def test_board(self):
        """ESTRUCTURA-TESTS-BOARD: ningún test de `board` queda en la raíz."""
        nombres = (
            "test_archivar", "test_cierra_trailer", "test_cierre_auto",
            "test_en_main_una_lectura", "test_estado_derivado",
            "test_files_no_juez", "test_plan_derivado",
            "test_recibo_cerrado_deriva", "test_returned_no_pega",
            "test_solape_a_la_linea", "test_status", "test_status_alta",
            "test_status_no_pisa",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )


if __name__ == "__main__":
    unittest.main()
