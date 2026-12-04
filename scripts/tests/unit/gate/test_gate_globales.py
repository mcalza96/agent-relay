"""Candado GATE-GLOBALES: el gate incremental no deja pasar lo que solo ve un candado global.

Dos veces main quedó rojo tras un «ok» incremental porque `test_sin_repetidos` y
`test_sin_tests_que_no_prueban` (tests que miran toda la suite, no un módulo) no corrieron.
Cada candado global se declara con `CANDADO_GLOBAL = True` y `_modulos_afectados` lo suma
siempre. Además toda fila de gate trae `modo` y el conteo `tests` de la corrida principal.
Todo con dobles: sin procesos, sin red, sin la gestión real.
"""
import ast
import io
import json
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from gate import runner as dw_gate  # noqa: E402
import gate.boundary as frontera  # noqa: E402
import tests  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

# Candado global: recorre todos los test_*.py; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

AQUI = Path(__file__).resolve().parents[2]
MARCA = re.compile(r"^CANDADO_GLOBAL\s*=\s*True\b", re.MULTILINE)
MOTIVO = re.compile(r'^MOTIVO_GLOBAL\s*=\s*["\'][^"\']+["\']', re.MULTILINE)

# Un nested "Ran 1 test" (test que lanza un subproceso) antes del resumen de la corrida principal.
SALIDA = """\
.
----------------------------------------------------------------------
Ran 1 test in 0.002s

OK
..s.F.E.
======================================================================
FAIL: test_x (test_a.A.test_x)
----------------------------------------------------------------------
Ran 12 tests in 3.210s

FAILED (failures=1, errors=1, skipped=1)
"""
CONTEO = {"corridos": 12, "fallidos": 1, "errores": 1, "saltados": 1}


class SeleccionTest(unittest.TestCase):
    """`_modulos_afectados` sobre un árbol falso servido por `git` doble."""

    ARBOL = {
        "scripts/mod_a.py": "x = 1\n",
        "scripts/tests/__init__.py": "",
        "scripts/tests/test_a.py": "import mod_a\n",
        "scripts/tests/test_global.py": "import unittest\n\nCANDADO_GLOBAL = True\n",
        "scripts/tests/test_comentado.py": "# CANDADO_GLOBAL = True\n",
        "scripts/tests/test_otro.py": "import unittest\n",
    }

    def _git(self, project, *args):
        if args[0] == "diff":
            return "scripts/mod_a.py\n"
        if args[0] == "ls-tree":
            return "\n".join(self.ARBOL) + "\n"
        if args[0] == "show":
            return self.ARBOL[args[1].split(":", 1)[1]]
        raise AssertionError(f"git inesperado: {args!r}")

    def seleccion(self):
        # El adapter consulta el `git` y la config del núcleo: se dobla aquí.
        from core import receipt_contract as contrato
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(contrato, "compartidos", return_value=set()):
            return dw_gate._modulos_afectados("p", "base", "head", "scripts/tests")

    def test_incluye_el_candado_global_aunque_el_diff_no_lo_toque(self):
        modulos, motivo = self.seleccion()
        self.assertIsNone(motivo)
        self.assertIn("test_global", modulos)
        self.assertIn("test_a", modulos)

    def test_modulo_sin_la_marca_no_se_agrega(self):
        modulos, _ = self.seleccion()
        self.assertEqual(modulos, ["test_a", "test_global"])  # ni test_otro ni la marca comentada


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class FilaTest(unittest.TestCase):
    """La fila completa y la incremental traen `modo` y `tests` de la corrida principal."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        gestion = base / "gestion"
        gestion.mkdir()
        self.scratch = base / "temporal"
        (self.scratch / "reports").mkdir(parents=True)
        config_local(self.project).write_text(
            'gestion = "%s"\ngate = "python3 adapters/gate/python_unittest.py correr --junit reports/junit.xml -- discover -s tests"\n'
            'junit = "reports/junit.xml"\n' % gestion)
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.sha = "a" * 40
        self.filas = []

    def politica(self, xml):
        (self.scratch / "reports" / "junit.xml").write_text(xml, encoding="utf-8")
        return frontera._leer_junit(str(self.scratch), "reports/junit.xml", str(self.project))

    JUNIT_ROJO = ('<?xml version="1.0"?><testsuite tests="12" failures="1" errors="1" '
                  'skipped="1"></testsuite>')

    def tearDown(self):
        self.temp.cleanup()

    def _git(self, repo, *args):
        a = list(args)
        if a[0] == "rev-parse" and a[1].endswith("^{tree}"):
            return "e" * 40
        if a == ["rev-parse", "--path-format=absolute", "--git-common-dir"]:
            return str(self.gitdir)
        raise AssertionError(f"git inesperado: {a!r}")

    def correr(self, funcion, **parches):
        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate, "_commit", side_effect=lambda p, s: s), \
             patch.object(dw_gate, "_registrar_gate", side_effect=lambda p, f: self.filas.append(f)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()):
            for nombre, valor in parches.items():
                patch.object(dw_gate, nombre, **valor).start()
            try:
                with self.assertRaises(ValueError):
                    funcion()
            finally:
                patch.stopall()
        return self.filas[-1]

    def test_gate_completo_trae_modo_y_conteo(self):
        politica = self.politica(self.JUNIT_ROJO)
        fila = self.correr(lambda: dw_gate.gate(self.project, self.sha),
                           _verificar_gate={"return_value": (1, politica, SALIDA)})
        self.assertEqual((fila["modo"], fila["tests"]), ("completa", CONTEO))

    def test_gate_incremental_trae_modo_y_conteo(self):
        politica = self.politica(self.JUNIT_ROJO)

        def corre(*_a, **_k):
            return 1, SALIDA, politica

        fila = self.correr(
            lambda: dw_gate._gate_incremental(self.project, self.sha, ["test_a"], "b" * 40),
            _correr_en_temporal={"side_effect": corre})
        self.assertEqual((fila["modo"], fila["tests"], fila["etapa"]),
                         ("incremental", CONTEO, "incremental"))

    def test_ok_con_saltados_y_junit_ausente(self):
        resumen, _ = self.politica(
            '<?xml version="1.0"?><testsuite tests="3" failures="0" errors="0" skipped="2"></testsuite>')
        self.assertEqual(frontera.conteo(resumen), {"corridos": 3, "fallidos": 0,
                                                 "errores": 0, "saltados": 2})
        fila = self.correr(lambda: dw_gate.gate(self.project, self.sha),
                           _verificar_gate={"return_value": (
                               1, (None, ["junit declarado y no generado"]), "sin resumen")})
        self.assertIsNone(fila["tests"])
        self.assertEqual(fila["motivo"], "sin-resultados")


def _recorridos(texto):
    """Líneas que recorren tests/ o scripts/ (glob/listdir/walk/discover)."""
    # Solo cuenta lo que apunta a tests/ o scripts/ (por nombre de ruta o patrón); un tmp propio no.
    apunta = re.compile(r"AQUI|HERE|SCRIPTS|RAIZ|ROOT|REPO|__file__|test_\*|scripts|discover")
    lineas = []
    for n in ast.walk(ast.parse(texto)):
        if not isinstance(n, ast.Call):
            continue
        f = n.func
        nombre = f.attr if isinstance(f, ast.Attribute) else getattr(f, "id", "")
        es_os_walk = nombre == "walk" and getattr(getattr(f, "value", None), "id", "") == "os"
        if (nombre in ("glob", "rglob", "listdir", "iterdir", "scandir", "discover") or es_os_walk) \
                and apunta.search(ast.get_source_segment(texto, n) or ""):
            lineas.append(n.lineno)
    return lineas


def _globales_sin_marca():
    """test_*.py que recorren la suite o el árbol sin declararse globales."""
    culpables = []
    for ruta in sorted(AQUI.glob("test_*.py")):
        texto = ruta.read_text(encoding="utf-8")
        if MARCA.search(texto):
            continue
        culpables.extend(f"{ruta.name}:{n}" for n in _recorridos(texto))
    return culpables


def _globales_sin_motivo():
    """Detector inverso: CANDADO_GLOBAL sin recorrido detectable ni MOTIVO_GLOBAL."""
    culpables = []
    for ruta in sorted(AQUI.glob("test_*.py")):
        texto = ruta.read_text(encoding="utf-8")
        marca = MARCA.search(texto)
        if not marca or _recorridos(texto) or MOTIVO.search(texto):
            continue
        culpables.append(f"{ruta.name}:{texto.count(chr(10), 0, marca.start()) + 1}")
    return culpables


class MarcaObligatoriaTest(unittest.TestCase):
    def test_todo_test_que_recorre_tests_o_scripts_declara_candado_global(self):
        self.assertEqual(_globales_sin_marca(), [],
                         "recorre tests/ o scripts/: agrega `CANDADO_GLOBAL = True` (el gate "
                         "incremental lo corre siempre) o no recorras el árbol")

    def test_el_detector_ve_un_candado_global_sin_marca(self):
        # Sin esto el candado de arriba pasaría en silencio si el detector dejara de detectar.
        with tempfile.TemporaryDirectory() as d:
            Path(d, "test_nuevo.py").write_text(
                'import glob, os\nAQUI = os.path.dirname(__file__)\n'
                'glob.glob(os.path.join(AQUI, "test_*.py"))\n')
            with patch.object(sys.modules[__name__], "AQUI", Path(d)):
                self.assertEqual(_globales_sin_marca(), ["test_nuevo.py:3"])


class DetectorInversoTest(unittest.TestCase):
    """Candado 1: ninguna marca global por inercia: recorrido o MOTIVO_GLOBAL."""

    def _detectar(self, textos):
        with tempfile.TemporaryDirectory() as d:
            for nombre, texto in textos.items():
                Path(d, nombre).write_text(texto, encoding="utf-8")
            with patch.object(sys.modules[__name__], "AQUI", Path(d)):
                return _globales_sin_motivo()

    def test_global_sin_recorrido_ni_motivo_falla(self):
        self.assertEqual(self._detectar({"test_injustificado.py": "CANDADO_GLOBAL = True\n"}),
                         ["test_injustificado.py:1"])

    def test_global_con_motivo_pasa(self):
        texto = 'CANDADO_GLOBAL = True\nMOTIVO_GLOBAL = "integracion con git real"\n'
        self.assertEqual(self._detectar({"test_motivado.py": texto}), [])

    def test_global_con_recorrido_pasa(self):
        texto = ('import glob, os\nCANDADO_GLOBAL = True\n'
                 'AQUI = os.path.dirname(__file__)\n'
                 'glob.glob(os.path.join(AQUI, "test_*.py"))\n')
        self.assertEqual(self._detectar({"test_recorre.py": texto}), [])

    def test_dev_worktree_ya_no_es_global_injustificado(self):
        # La marca de 17ba1b6d entró sin recorrido ni motivo: no debe volver.
        culpables = [c for c in _globales_sin_motivo()
                     if c.split(":", 1)[0].startswith("test_dw_")]
        self.assertEqual(culpables, [])


class SeleccionDevWorktreeTest(unittest.TestCase):
    """Candado de mapeo: un cambio en dw elige solo el test_dw_<módulo> que lo importa."""

    def setUp(self):
        # Contenido real de los dos módulos vecinos: con un `import *` aquí
        # entraría el ancla SIEMPRE y cierre sería elegido por un diff de preview.
        preview = (AQUI / "test_dw_preview.py").read_text(encoding="utf-8")
        cierre = (AQUI / "test_dw_cierre.py").read_text(encoding="utf-8")
        self.arbol = {
            "scripts/launcher/load.py": "x = 1\n",
            "scripts/worktree/preview.py": "def preparar(): pass\n",
            "scripts/worktree/close.py": "def cerrar(): pass\n",
            "scripts/tests/__init__.py": "",
            "scripts/tests/test_carga.py": "import launcher.load as carga\n",  # puente retirado: el destino
            "scripts/tests/test_dw_preview.py": preview,
            "scripts/tests/test_dw_cierre.py": cierre,
        }

    def seleccion(self, *cambiados):
        from core import receipt_contract as contrato

        def git(project, *args):
            if args[0] == "diff":
                return "\n".join(cambiados) + "\n"
            if args[0] == "ls-tree":
                return "\n".join(self.arbol) + "\n"
            if args[0] == "show":
                return self.arbol[args[1].split(":", 1)[1]]
            raise AssertionError(f"git inesperado: {args!r}")

        with patch.object(dw_gate, "git", side_effect=git), \
             patch.object(contrato, "compartidos", return_value=set()):
            modulos, motivo = dw_gate._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        return modulos

    def test_diff_solo_carga_no_elige_test_dw(self):
        self.assertEqual(self.seleccion("scripts/launcher/load.py"), ["test_carga"])

    def test_diff_preview_elige_preview_y_no_cierre(self):
        self.assertEqual(self.seleccion("scripts/worktree/preview.py"), ["test_dw_preview"])


class PresupuestoGlobalesTest(unittest.TestCase):
    """Formato y acumulación de `[presupuesto-globales]` (scripts/tests/__init__.py), con tiempos inyectados."""

    def test_el_tope_es_10s_decision_del_dueno(self):
        self.assertEqual(tests.TOPE_GLOBALES_S, 10.0)

    def test_dentro_del_presupuesto(self):
        self.assertEqual(tests._linea_globales({"test_a": 4.0, "test_b": 3.04}),
                         "[presupuesto-globales] 7.0 s de 10.0 s")

    def test_sobre_el_presupuesto_nombra_los_3_mas_lentos(self):
        tiempos = {"test_a": 5.0, "test_b": 4.0, "test_c": 3.0, "test_d": 0.5}
        self.assertEqual(tests._linea_globales(tiempos),
                         "[presupuesto-globales] 12.5 s supera 10.0 s: "
                         "test_a (5.0 s), test_b (4.0 s), test_c (3.0 s)")

    def test_sin_globales_no_imprime(self):
        self.assertIsNone(tests._linea_globales({}))

    def test_acumula_por_modulo_un_test_de_un_candado_global(self):
        ticks = iter([1000.0, 1002.5])
        real, antes = tests._ahora, dict(tests._tiempo_globales)
        lentos = len(tests._unitarios_lentos)
        tests._ahora = lambda: next(ticks)
        try:
            Global("ejecuta").run(unittest.TestResult())
            self.assertEqual(tests._tiempo_globales[__name__] - antes.get(__name__, 0.0), 2.5)
        finally:
            tests._ahora = real
            del tests._unitarios_lentos[lentos:]  # el reloj simulado no es un unitario lento real
            tests._tiempo_globales.clear()
            tests._tiempo_globales.update(antes)


class PresupuestoProcesosTest(unittest.TestCase):
    """Candado 1 de MEDIR-PROCESOS: conteo por test y formato exacto del aviso."""

    def test_formato_top_10_exacto(self):
        conteos = {"test_a": 5, "test_b": 3, "test_c": 1}
        self.assertEqual(
            tests._linea_procesos(conteos),
            "[presupuesto-procesos] top 10 tests por procesos (9): "
            "test_a (5), test_b (3), test_c (1)")

    def test_sin_procesos_no_imprime_y_top_10_recorta(self):
        self.assertIsNone(tests._linea_procesos({}))
        conteos = {f"test_{i:02d}": i for i in range(12)}
        linea = tests._linea_procesos(conteos)
        self.assertIn("(66)", linea)  # N es el total de procesos, no el de tests
        self.assertNotIn("test_00", linea)
        self.assertIn("test_11 (11)", linea)

    def test_popen_doble_cuenta_por_test(self):
        guardado = dict(tests._procesos_por_test)
        try:
            tests._procesos_por_test.clear()
            with patch.dict(tests._actual,
                            {"id": "mod.Caso.test", "integracion": True}, clear=True), \
                 patch.object(tests, "_popen_original", lambda self, *a, **k: None):
                tests._popen_vigilado(object(), "git")
                tests._popen_vigilado(object(), "git")
            self.assertEqual(tests._procesos_por_test, {"mod.Caso.test": 2})
            self.assertEqual(
                tests._linea_procesos(tests._procesos_por_test),
                "[presupuesto-procesos] top 10 tests por procesos (2): mod.Caso.test (2)")
        finally:
            tests._procesos_por_test.clear()
            tests._procesos_por_test.update(guardado)


class Global(unittest.TestCase):
    def ejecuta(self):
        pass


if __name__ == "__main__":
    unittest.main()
