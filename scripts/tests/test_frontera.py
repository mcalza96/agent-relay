"""FRONTERA-UNICA: la frontera se cumple sola, con deuda que solo achica.

Una función (`frontera.violaciones`) recorre el árbol; el test exige que la
deuda de `frontera.txt` y las violaciones coincidan en los dos sentidos, y que
`crece` no permita subir deuda sin el OK del dueño. Todo con tempdirs: ni un
subproceso, ni red, ni la gestión real.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tempfile
import time
import unittest
from collections import Counter
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
RAIZ = HERE.parents[1]
sys.path.insert(0, str(HERE.parent))
import frontera  # noqa: E402
from dw import registro as dw_registro  # noqa: E402
from integracion import integracion  # noqa: E402
import repo_base  # noqa: E402

CANDADO_GLOBAL = True


def _arbol():
    """Árbol mínimo con un archivo por capa; devuelve (raiz, rutas)."""
    temp = tempfile.TemporaryDirectory()
    raiz = Path(temp.name)
    rutas = {}
    for rel, texto in {
        "scripts/harness.py": "_PRIMITIVA_CAPACIDAD = {'estado': 'BASICA'}\n",
        "scripts/frontera.py": "",
        "scripts/nucleo.py": "import adapters.nuevo.mod\nVALOR = 'OPENCODE'\n",
        "adapters/opencode/harness.py":
            "MARCAS = ('marca_opencode',)\nimport nucleo\ndef crear(root): pass\n"
            "def no_primitiva(): pass\n",
        "adapters/opencode/wake.py": "def nuestra(): pass\n",
        "adapters/claude/harness.py": "MARCAS = ()\n",
    }.items():
        destino = raiz / rel
        destino.parent.mkdir(parents=True, exist_ok=True)
        destino.write_text(texto, encoding="utf-8")
        rutas[rel] = destino
    return temp, raiz, rutas


class FronteraTest(unittest.TestCase):
    def test_deuda_y_violaciones_coinciden_en_el_arbol_real(self):
        deuda = frontera.parse_deuda((RAIZ / "scripts" / "frontera.txt").read_text(encoding="utf-8"))
        faltan, muertas = frontera.conciliar(deuda, frontera.violaciones(RAIZ))
        self.assertEqual((faltan, muertas), ([], []),
                         f"violaciones sin deuda: {faltan}; entradas muertas: {muertas}")

    def test_las_siete_reglas_se_derivan_del_arbol(self):
        temp, raiz, rutas = _arbol()
        with temp:
            (raiz / "scripts" / "extra").mkdir()
            (raiz / "scripts" / "extra" / "x.py").write_text("x = 1\n")
            (raiz / "adapters" / "claude" / "x.js").write_text(
                "import { y } from '../opencode/y.js';\nexport function publica() {}\n", encoding="utf-8")
            (raiz / "adapters" / "lib").mkdir()
            (raiz / "adapters" / "lib" / "shell.js").write_text(
                "// comentario\nconst opencode = 1;\n", encoding="utf-8")
            (raiz / "scripts" / "largo.py").write_text("x = 1\n" * 1001, encoding="utf-8")
            (raiz / "adapters" / "opencode" / "largo.py").write_text("x = 1\n" * 601, encoding="utf-8")
            v = frontera.violaciones(raiz)
            self.assertIn(("R0", "scripts/extra", ""), v)
            self.assertIn(("R1", "scripts/nucleo.py", "adapters"), v)
            self.assertIn(("R2", "scripts/nucleo.py", "opencode"), v)
            self.assertIn(("R2", "adapters/lib/shell.js", "opencode"), v)
            self.assertIn(("R3", "adapters/opencode/harness.py", "nucleo"), v)
            self.assertIn(("R4", "adapters/opencode/wake.py", "nuestra"), v)
            self.assertIn(("R5", "scripts/largo.py", "1001"), v)
            self.assertIn(("R5", "adapters/opencode/largo.py", "601"), v)
            self.assertIn(("R6", "adapters/claude/x.js", "opencode/y.js"), v)

    def test_adapter_nuevo_queda_vetado_sin_tocar_la_deuda(self):
        """Un directorio nuevo `adapters/x/` con código público entra rojo."""
        temp, raiz, _ = _arbol()
        with temp:
            (raiz / "adapters" / "x").mkdir()
            (raiz / "adapters" / "x" / "harness.py").write_text(
                "MARCAS = ()\ndef crear(root): pass\n", encoding="utf-8")
            (raiz / "adapters" / "x" / "wake.py").write_text(
                "def nueva_capacidad(): pass\n", encoding="utf-8")
            nucleo = raiz / "scripts" / "nucleo.py"
            nucleo.write_text(nucleo.read_text(encoding="utf-8") + "\nX_CLIENTE = 1\n",
                              encoding="utf-8")
            v = frontera.violaciones(raiz)
            self.assertIn(("R4", "adapters/x/wake.py", "nueva_capacidad"), v)
            self.assertIn(("R2", "scripts/nucleo.py", "x"), v)  # nombre de dir = marca

    def test_rojo_en_verde_marca_que_la_lista_vieja_no_veia(self):
        """Captura el hueco viejo: `OPENCODE` en un identificador pasaba el
        candado de marcas fijas (sensible a mayúsculas y solo cadenas); R2 lo ve.
        """
        temp, raiz, _ = _arbol()
        with temp:
            (raiz / "scripts" / "nuevo.py").write_text("OPENCODE_bin = 1\n", encoding="utf-8")
            (raiz / "scripts" / "nuevo.js").write_text("const OPENCODE = 1;\n", encoding="utf-8")
            viejas = ("opencode", "session_v2")
            fuente = (raiz / "scripts" / "nuevo.py").read_text(encoding="utf-8")
            self.assertFalse(any(m in fuente for m in viejas))  # viejo: verde
            v = frontera.violaciones(raiz)
            self.assertIn(("R2", "scripts/nuevo.py", "opencode"), v)  # nuevo: rojo
            self.assertIn(("R2", "scripts/nuevo.js", "opencode"), v)  # el JS también

    def test_palabra_compuesta_no_es_la_marca(self):
        """Rojo sin el fix: «errores falsos' no nombra el harness 'falso'."""
        temp, raiz, _ = _arbol()
        with temp:
            falso = raiz / "adapters" / "falso" / "harness.py"
            falso.parent.mkdir(parents=True)
            falso.write_text("MARCAS = ()\n", encoding="utf-8")
            (raiz / "scripts" / "prosa.py").write_text(
                'TEXTO = "los errores falsos del fondo"\n', encoding="utf-8")
            v = frontera.violaciones(raiz)
            self.assertFalse(any(r == "R2" and p == "scripts/prosa.py"
                                 for r, p, _ in v))

    def test_marca_dentro_de_palabra_o_frase_sigue_violando(self):
        """`opencode_wrapper` y «opencode run» siguen siendo la marca opencode."""
        temp, raiz, _ = _arbol()
        with temp:
            (raiz / "scripts" / "wrapper.py").write_text(
                "opencode_wrapper = 1\n", encoding="utf-8")
            (raiz / "scripts" / "run.py").write_text(
                'TEXTO = "opencode run"\n', encoding="utf-8")
            v = frontera.violaciones(raiz)
            self.assertIn(("R2", "scripts/wrapper.py", "opencode"), v)
            self.assertIn(("R2", "scripts/run.py", "opencode"), v)

    def test_marca_varias_palabras_viola_por_tokens_contiguos(self):
        """R3: `session_v2` se tokeniza y viola si sus tokens salen juntos."""
        temp, raiz, _ = _arbol()
        with temp:
            marca = raiz / "adapters" / "sesiones" / "harness.py"
            marca.parent.mkdir(parents=True)
            marca.write_text("MARCAS = ('session_v2',)\n", encoding="utf-8")
            (raiz / "scripts" / "sesiones.py").write_text(
                "from session_v2 import filas\n", encoding="utf-8")
            v = frontera.violaciones(raiz)
            self.assertIn(("R2", "scripts/sesiones.py", "session_v2"), v)

    def test_excepcion_muerta_falla(self):
        deuda = {("R4", "adapters/a/wake.py", "ya_no_existe"): "WAKE-ADAPTER-FINO"}
        faltan, muertas = frontera.conciliar(deuda, set())
        self.assertEqual(faltan, [])
        self.assertEqual(muertas, [("R4", "adapters/a/wake.py", "ya_no_existe")])

    def test_crece_rechaza_entrada_nueva_y_tope_mayor(self):
        base = "R1 scripts/x.py:adapters  # NUCLEO-MODULO-UNICO\n" \
               "R5 scripts/dream.py:1384  # CORTE\n"
        self.assertEqual(frontera.crece(base, base), [])
        nueva = base + "R1 scripts/y.py:adapters  # NUCLEO-MODULO-UNICO\n"
        self.assertEqual(len(frontera.crece(base, nueva)), 1)
        mayor = base.replace("dream.py:1384", "dream.py:1500")
        self.assertIn("tope mayor", frontera.crece(base, mayor)[0])

    def test_crece_acepta_achicar_y_el_congelamiento_inicial(self):
        base = "R1 scripts/x.py:adapters  # NUCLEO-MODULO-UNICO\n" \
               "R5 scripts/dream.py:1384  # CORTE\n"
        achica = "R1 scripts/x.py:adapters  # NUCLEO-MODULO-UNICO\n" \
                 "R5 scripts/dream.py:1200  # CORTE\n"
        self.assertEqual(frontera.crece(base, achica), [])
        self.assertEqual(frontera.crece("", achica), [])  # primera frontera.txt
        self.assertEqual(frontera.crece(None, None), [])

    def test_ok_del_dueno_no_es_cualquier_candados_ok(self):
        self.assertFalse(frontera.ok_dueno("refactor de prueba"))
        self.assertFalse(frontera.ok_dueno("OK del dueño sin cita"))
        self.assertFalse(frontera.ok_dueno("M-1234"))
        self.assertTrue(frontera.ok_dueno("OK del dueño M-1234: sube el tope de dream"))

    def test_r7_congela_el_literal_de_la_cola_fuera_de_lector_y_lanzador(self):
        """Rojo-sin-fix: un archivo nuevo que nombra la cola entra como R7.

        El lector (`dw/nucleo.py`), el lanzador (`lanzar.py`), los tests y las
        llamadas a metodos `lanzar` quedan fuera: ninguno es un lector nuevo.
        """
        temp, raiz, _ = _arbol()
        with temp:
            (raiz / "scripts" / "lector_nuevo.py").write_text(
                "LOG = '.lanzar/log'\nRECIBO = '.lanzar/x.delivery'\n", encoding="utf-8")
            (raiz / "scripts" / "dw").mkdir()
            (raiz / "scripts" / "dw" / "nucleo.py").write_text(
                "LOG = '.lanzar/log'\n", encoding="utf-8")
            (raiz / "scripts" / "lanzar.py").write_text(
                "LOG = '.lanzar/log'\n", encoding="utf-8")
            (raiz / "scripts" / "tests").mkdir()
            (raiz / "scripts" / "tests" / "test_fixture.py").write_text(
                "LOG = '.lanzar/log'\n", encoding="utf-8")
            (raiz / "scripts" / "metodo.py").write_text(
                "sid = h.lanzar(pedido)\nsid = p.lanzar_proceso(pedido)\n", encoding="utf-8")
            v = frontera.violaciones(raiz)
            self.assertIn(("R7", "scripts/lector_nuevo.py", "2"), v)
            exentos = ("scripts/dw/nucleo.py", "scripts/lanzar.py",
                       "scripts/tests/test_fixture.py", "scripts/metodo.py")
            self.assertFalse(any(r == "R7" and p in exentos for r, p, _ in v))

    def test_r7_deuda_solo_achica_y_cubre_conteo_menor(self):
        base = "R7 scripts/lector.py:4  # LANZAR-LECTOR-CANDADO\n"
        self.assertEqual(frontera.crece(base, base), [])
        mayor = "R7 scripts/lector.py:5  # LANZAR-LECTOR-CANDADO\n"
        self.assertIn("tope mayor", frontera.crece(base, mayor)[0])
        nueva = base + "R7 scripts/otro.py:1  # LANZAR-LECTOR-CANDADO\n"
        self.assertIn("entrada nueva", frontera.crece(base, nueva)[0])
        achica = "R7 scripts/lector.py:2  # LANZAR-LECTOR-CANDADO\n"
        self.assertEqual(frontera.crece(base, achica), [])
        deuda = frontera.parse_deuda(base)
        self.assertTrue(frontera._cubre(deuda, ("R7", "scripts/lector.py", "2")))
        _, muertas = frontera.conciliar(deuda, {("R7", "scripts/lector.py", "2")})
        self.assertEqual(muertas, [])
        _, muertas = frontera.conciliar(deuda, set())
        self.assertEqual(muertas, [("R7", "scripts/lector.py", "4")])

    def test_r7_no_se_confunde_con_el_tope_r5_del_mismo_archivo(self):
        """El trinquete distingue regla y ruta: R7 no hereda el tope R5."""
        base = "R5 scripts/lector.py:100  # CORTE\n"
        nueva = base + "R7 scripts/lector.py:1  # LANZAR-LECTOR-CANDADO\n"
        self.assertIn("entrada nueva", frontera.crece(base, nueva)[0])

    def test_toda_entrada_r7_de_la_deuda_congelada_se_parsea(self):
        """Candado del formato: `_DEUDA_RE` sigue aceptando R7 al congelar."""
        texto = (RAIZ / "scripts" / "frontera.txt").read_text(encoding="utf-8")
        entradas = [linea.strip() for linea in texto.splitlines()
                    if linea.strip().startswith("R7 ")]
        self.assertTrue(entradas, "no hay entradas R7 congeladas que candadar")
        deuda = frontera.parse_deuda("\n".join(entradas))
        self.assertEqual(len(deuda), len(entradas), "parse_deuda dejó fuera alguna R7")
        self.assertTrue(all(clave[0] == "R7" for clave in deuda))

    def test_deuda_r7_coteja_exacto_con_el_arbol_real(self):
        """R2: el gate concilia con la regla del skill, que coteja R7 por clave
        exacta (sin el trinquete numérico del repo). Si un lector mueve
        ocurrencias del literal, la deuda vieja deja «violación sin deuda» y
        «entrada muerta» aunque `conciliar` del repo diga que la cubre.
        Regenerar desde `violaciones` restaura el cotejo por (regla, ruta,
        detalle) sin tocar el trinquete ni la base de comparación."""
        texto = (RAIZ / "scripts" / "frontera.txt").read_text(encoding="utf-8")
        en_deuda = {k for k in frontera.parse_deuda(texto) if k[0] == "R7"}
        reales = {v for v in frontera.violaciones(RAIZ) if v[0] == "R7"}
        self.assertEqual(en_deuda, reales,
                         f"solo en deuda: {sorted(en_deuda - reales)}; "
                         f"solo en el árbol: {sorted(reales - en_deuda)}")

    def test_cabe_en_el_presupuesto_de_candados_globales(self):
        """FRONTERA-POR-CONTEO (dueño 2026-11-26): el costo se mide en trabajo,
        no en segundos; un tope de reloj salía rojo con la máquina cargada
        (G-624, G-668). Lineal = cada archivo se lee y se parsea un número fijo
        de veces; una pasada cuadrática rompe esto con cualquier carga."""
        lecturas, parses = Counter(), Counter()
        leer, parse = frontera._leer, frontera.ast.parse
        with patch.object(frontera, "_leer", lambda p: lecturas.update([p]) or leer(p)), \
                patch.object(frontera.ast, "parse", lambda src, *a, **k: parses.update([k.get("filename")]) or parse(src, *a, **k)):
            frontera.violaciones(RAIZ)
        self.assertLessEqual(max(lecturas.values()), 4, lecturas.most_common(3))
        self.assertLessEqual(max(parses.values()), 2, parses.most_common(3))


class TrinqueteTest(unittest.TestCase):
    """TESTS-TRINQUETE: T1-T4 sobre arboles temporales, sin correr la suite."""

    def _arbol_tests(self, codigo: str):
        """Arbol mínimo con un test de muestra; devuelve (temp, raiz)."""
        temp = tempfile.TemporaryDirectory()
        raiz = Path(temp.name)
        for rel in ("scripts/harness.py", "scripts/frontera.py", "scripts/frontera.txt",
                    "scripts/tests/__init__.py"):
            destino = raiz / rel
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text("", encoding="utf-8")
        (raiz / "scripts/tests/test_muestra.py").write_text(codigo, encoding="utf-8")
        return temp, raiz

    def _ts(self, raiz):
        return {v for v in frontera.violaciones(raiz) if v[0].startswith("T")}

    def test_rojo_sin_fix_subprocess_y_sleep_pasan_en_la_base_y_hoy_se_rechazan(self):
        """Antes: `violaciones` no veía T. Hoy: T1 y T2, con receta en el rechazo."""
        temp, raiz = self._arbol_tests(
            "import subprocess\nimport time\n\nclass MuestraTest:\n"
            "    def test_git(self): subprocess.run(['git', 'status'])\n"
            "    def test_sueno(self): time.sleep(1)\n")
        with temp:
            v = self._ts(raiz)
            self.assertIn(("T1", "scripts/tests/test_muestra.py", "MuestraTest.test_git"), v)
            self.assertIn(("T2", "scripts/tests/test_muestra.py", "MuestraTest.test_sueno"), v)
            faltan, _ = frontera.conciliar({}, v)
            texto = " ".join(" ".join(f) for f in faltan)
            self.assertIn("worktree_fixture() de scripts/tests/worktree_fixture.py", texto)
            self.assertIn("reloj_simulado() de scripts/tests/worktree_fixture.py", texto)

    def test_t3_exige_lento_en_integracion_y_lo_acepta_con_motivo(self):
        temp, raiz = self._arbol_tests(
            "from integracion import integracion\nfrom worktree_fixture import lento\n\n"
            "@integracion\nclass MuestraTest:\n"
            "    def test_sin_marcar(self): pass\n"
            "    @lento('proceso real')\n    def test_marcado(self): pass\n")
        with temp:
            v = self._ts(raiz)
            self.assertIn(("T3", "scripts/tests/test_muestra.py", "MuestraTest.test_sin_marcar"), v)
            self.assertFalse(any(x[2] == "MuestraTest.test_marcado" and x[0] == "T3" for x in v))

    def test_deuda_t_se_escribe_con_doble_dos_puntos_y_vive_en_crece(self):
        deuda = frontera.parse_deuda(
            "T1 scripts/tests/test_muestra.py::MuestraTest.test_git  # TESTS-TRINQUETE\n")
        self.assertEqual(deuda, {("T1", "scripts/tests/test_muestra.py",
                                  "MuestraTest.test_git"): "TESTS-TRINQUETE"})
        self.assertIn("::", frontera.formatear_deuda(deuda))
        base = frontera.formatear_deuda(deuda)
        nueva = base + "T2 scripts/tests/test_muestra.py::MuestraTest.test_sueno  # OTRO\n"
        self.assertEqual(len(frontera.crece(base, nueva)), 1)

    def test_toda_entrada_t_de_la_deuda_congelada_se_parsea(self):
        """Candado r3: cada T real de frontera.txt la reconoce parse_deuda.

        Si `_DEUDA_RE` deja de aceptar T[1-4], `parse_deuda` lanza ValueError y
        este test falla. Es el mismo método de siempre: no agrega deuda T.
        """
        texto = (RAIZ / "scripts" / "frontera.txt").read_text(encoding="utf-8")
        entradas_t = []
        for linea in texto.splitlines():
            partes = linea.strip().split(maxsplit=1)
            if partes and partes[0] in ("T1", "T2", "T3", "T4"):
                entradas_t.append(linea.strip())
        self.assertTrue(entradas_t, "no hay entradas T congeladas que candadar")
        deuda = frontera.parse_deuda("\n".join(entradas_t))
        self.assertEqual(len(deuda), len(entradas_t),
                         "parse_deuda dejó fuera alguna entrada T")

    def test_entrada_t_que_ya_no_hace_falta_falla(self):
        deuda = {("T1", "scripts/tests/test_muestra.py", "MuestraTest.test_git"): "TESTS-TRINQUETE"}
        _, muertas = frontera.conciliar(deuda, set())
        self.assertEqual(muertas, [("T1", "scripts/tests/test_muestra.py", "MuestraTest.test_git")])

    def test_t4_no_juzga_sin_cinco_corridas_y_si_con_mediana_sobre_10ms(self):
        id_lento = "scripts/tests/test_muestra.py::MuestraTest.test_lento"
        id_corto = "scripts/tests/test_muestra.py::MuestraTest.test_corto"
        historial = {id_lento: [20, 30, 40, 50, 60], id_corto: [20, 30]}
        self.assertEqual(frontera.violaciones_tiempo(historial),
                         {("T4", "scripts/tests/test_muestra.py", "MuestraTest.test_lento")})
        self.assertEqual(frontera.violaciones_tiempo(historial, lentos=[id_lento]), set())

    def test_t4_lee_el_hermano_de_gates_jsonl_una_sola_fuente(self):
        with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False, encoding="utf-8") as f:
            ruta = f.name
            for ms in (8, 9, 10, 12, 14):
                f.write(json.dumps({"inicio": "2026-11-24T00:00:00+00:00",
                                    "id": "scripts/tests/test_muestra.py::MuestraTest.test_x",
                                    "ms": ms}) + "\n")
        try:
            historial = frontera.historial_duraciones(ruta)
            self.assertEqual(len(historial["scripts/tests/test_muestra.py::MuestraTest.test_x"]), 5)
            self.assertEqual(frontera.violaciones_tiempo(historial), set())  # mediana 10
            self.assertEqual(frontera.violaciones_tiempo(historial, tope_ms=9),
                             {("T4", "scripts/tests/test_muestra.py", "MuestraTest.test_x")})
        finally:
            os.unlink(ruta)


class FixtureTrinqueteTest(unittest.TestCase):
    """El fixture, el reloj y el cronómetro: las herramientas que se enseñan."""

    def test_lento_exige_motivo_y_se_lee_sin_llamarlo(self):
        from worktree_fixture import es_lento, lento
        with self.assertRaises(ValueError):
            lento("")
        self.assertEqual(es_lento(lento("proceso real")(lambda: None)), "proceso real")
        self.assertIsNone(es_lento(lambda: None))

    def test_entorno_limpio_no_hereda_el_puente_del_gate(self):
        """Candado: quita las variables del gate y solo el PYTHONPATH del puente."""
        from worktree_fixture import _VARIABLES_GATE, entorno_limpio
        with tempfile.TemporaryDirectory() as tmp:
            puente = Path(tmp) / "puente"
            puente.mkdir()
            (puente / "sitecustomize.py").write_text(
                'os.environ.get("SCRUM_TEST_DURACIONES"); instalar_cronometro()\n',
                encoding="utf-8")
            heredado = dict(os.environ)
            heredado.update({nombre: f"heredada-{nombre}" for nombre in _VARIABLES_GATE})
            heredado["PYTHONPATH"] = os.pathsep.join((str(puente), "/scripts/tests"))
            limpio = entorno_limpio(heredado, skill="/skill-del-test", home="/home-del-test")
        for nombre in _VARIABLES_GATE:
            self.assertNotIn(nombre, limpio)
        self.assertEqual(limpio["PYTHONPATH"], "/scripts/tests")
        self.assertEqual((limpio["SCRUM_SKILL"], limpio["HOME"]),
                         ("/skill-del-test", "/home-del-test"))

    def test_reloj_simulado_avanza_sin_dormir_y_espera_con_tope(self):
        from worktree_fixture import reloj_simulado
        reloj = reloj_simulado()
        t0 = time.perf_counter()
        reloj.dormir(3600)
        self.assertLess(time.perf_counter() - t0, 0.1)
        self.assertEqual(reloj.ahora(), 3600)
        self.assertFalse(reloj.esperar(lambda: False, tope=5, paso=1))

    @integracion
    def test_fixture_comun_clona_la_plantilla_una_sola_vez(self):
        """Reusa el fixture que ya existía: una plantilla, muchos clones."""
        import worktree_fixture as wf
        with tempfile.TemporaryDirectory() as tmp:
            primera, segunda = Path(tmp) / "a", Path(tmp) / "b"
            wf.init_desde_plantilla(primera)
            wf.init_desde_plantilla(segunda)
            self.assertTrue((primera / ".git").exists())
            self.assertTrue((segunda / ".git").exists())
            self.assertEqual(wf.preparaciones()["desde_cero"], 1)
            wf.cleanup(primera)
            wf.cleanup(segunda)

    @integracion
    def test_cronometro_escribe_la_duracion_en_un_solo_archivo(self):
        """Se corre aparte: el cronómetro parchea TestCase.run en el proceso."""
        from worktree_fixture import entorno_cronometro, entorno_limpio
        with tempfile.TemporaryDirectory() as tmp:
            ruta = Path(tmp) / "duraciones.jsonl"
            codigo_suite = (
                "import unittest\n"
                "class T(unittest.TestCase):\n"
                "    def test_x(self): pass\n"
                "unittest.main(exit=False)\n")
            codigo = (
                "import sys\n"
                f"sys.path.insert(0, {str(HERE)!r})\n"
                "from worktree_fixture import instalar_cronometro\n"
                "instalar_cronometro()\n" + codigo_suite)
            entorno = dict(entorno_limpio(), SCRUM_TEST_DURACIONES=str(ruta))
            proc = subprocess.run([sys.executable, "-c", codigo], capture_output=True,
                                  text=True, env=entorno)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            # `run` ya esperó al hijo: sin sleep, el archivo está o hay una causa
            # real (stderr del hijo). Antes un FileNotFoundError opaco tapaba la
            # marca heredada del gate que impedía instalar el cronómetro.
            self.assertTrue(ruta.exists(), f"sin duraciones (rc={proc.returncode}): {proc.stderr}")
            filas = [json.loads(linea) for linea in ruta.read_text(encoding="utf-8").splitlines()]
            self.assertEqual(len(filas), 1)
            self.assertEqual(filas[0]["id"], "__main__.T.test_x")
            self.assertGreaterEqual(filas[0]["ms"], 0)

            # r2: el puente va por ruta absoluta y calla aunque el cwd del gate
            # no tenga scripts/tests (antes Python escribía "Error in
            # sitecustomize" a stderr y el gate lo tomaba como salida sin conteo).
            from dw import gate as dw_gate
            puente = entorno_cronometro(str(ruta))
            self.assertTrue(Path(puente["SCRUM_TEST_FUENTE_CRONOMETRO"]).is_absolute())
            self.assertTrue(Path(puente["SCRUM_TEST_FUENTE_CRONOMETRO"]).is_file())
            sin_cronometro = subprocess.run([sys.executable, "-c", codigo_suite], cwd=tmp,
                                            capture_output=True, text=True, env=entorno_limpio())
            # El puente bajo prueba se arma sobre el entorno limpio: solo este
            # test reintroduce sus propias variables del cronómetro.
            con_cronometro = subprocess.run([sys.executable, "-c", codigo_suite], cwd=tmp,
                                            capture_output=True, text=True,
                                            env=dict(entorno_limpio(), **puente))
            # La duración que imprime unittest («Ran 1 test in 0.001s») varía entre corridas:
            # se compara la salida sin ese número.
            sin_tiempo = lambda t: re.sub(r" in \d+\.\d+s", " in Xs", t)
            self.assertEqual((con_cronometro.stdout, sin_tiempo(con_cronometro.stderr)),
                             (sin_cronometro.stdout, sin_tiempo(sin_cronometro.stderr)))
            # El conteo lo da el JUnit por el lector único, no la salida.
            from dw import fallos
            scratch = Path(tmp) / "scratch"
            (scratch / "reports").mkdir(parents=True, exist_ok=True)
            (scratch / "reports" / "junit.xml").write_text(
                '<?xml version="1.0"?><testsuite tests="1" failures="0" errors="0" skipped="0">'
                '<testcase classname="__main__.T" name="test_x" time="0.001"/></testsuite>',
                encoding="utf-8")
            resumen, _ = fallos._leer_junit(str(scratch), "reports/junit.xml", str(Path(tmp)))
            self.assertEqual(fallos.conteo(resumen),
                             {"corridos": 1, "fallidos": 0, "errores": 0, "saltados": 0})


@integracion
class FronteraChokepointTest(unittest.TestCase):
    """Rojo-en-verde en el punto real: `registrar-pr` rechaza sin gastar gate."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.project = Path(self.temp.name) / "repo"
        self.project.mkdir()
        (self.project / "scripts").mkdir()
        (self.project / "adapters" / "opencode").mkdir(parents=True)
        (self.project / "scripts" / "harness.py").write_text(
            "_PRIMITIVA_CAPACIDAD = {'estado': 'B'}\n", encoding="utf-8")
        (self.project / "scripts" / "base_marca.py").write_text(
            "VALOR = 'opencode'\n", encoding="utf-8")
        (self.project / "scripts" / "frontera.txt").write_text(
            "R2 scripts/base_marca.py:opencode  # BASE\n", encoding="utf-8")
        (self.project / "adapters" / "opencode" / "harness.py").write_text(
            "MARCAS = ()\ndef crear(root): pass\n", encoding="utf-8")
        repo_base.clonar(self.project)
        self._git("add", ".")
        subprocess.run(["git", "-C", str(self.project), "-c", "user.name=T",
                        "-c", "user.email=t@x", "commit", "-qm", "base"],
                       check=True, capture_output=True)
        self.base = self._git("rev-parse", "HEAD").strip()

    def tearDown(self):
        self.temp.cleanup()

    def _git(self, *args):
        return subprocess.run(["git", "-C", str(self.project), *args],
                              check=True, capture_output=True, text=True).stdout

    def _commit(self, mensaje):
        self._git("add", "-A")
        subprocess.run(["git", "-C", str(self.project), "-c", "user.name=T",
                        "-c", "user.email=t@x", "commit", "-qm", mensaje],
                       check=True, capture_output=True)
        return self._git("rev-parse", "HEAD").strip()

    def test_registrar_pr_rechaza_la_marca_nueva_sin_tocar_la_deuda(self):
        (self.project / "scripts" / "nuevo.py").write_text("OPENCODE_cliente = 1\n", encoding="utf-8")
        head = self._commit("nueva marca en el nucleo")
        with self.assertRaises(ValueError) as salida:
            dw_registro._exigir_frontera(str(self.project), self.base, head)
        self.assertIn("R2 scripts/nuevo.py:opencode", str(salida.exception))
        self.assertIn("no se corre el gate", str(salida.exception))

    def test_registrar_pr_rechaza_subprocess_directo_y_ensena_el_fixture(self):
        """Rojo-en-verde del candado T1, antes del gate y con la receta."""
        (self.project / "scripts" / "tests").mkdir(exist_ok=True)
        (self.project / "scripts" / "tests" / "test_nuevo.py").write_text(
            "import subprocess\n\nclass NuevoTest:\n"
            "    def test_git(self): subprocess.run(['git', 'status'])\n", encoding="utf-8")
        head = self._commit("test con git directo")
        with self.assertRaises(ValueError) as salida:
            dw_registro._exigir_frontera(str(self.project), self.base, head)
        texto = str(salida.exception)
        self.assertIn("T1 scripts/tests/test_nuevo.py:NuevoTest.test_git", texto)
        self.assertIn("worktree_fixture() de scripts/tests/worktree_fixture.py", texto)
        self.assertIn("no se corre el gate", texto)

    def test_subir_deuda_exige_ok_del_dueno_en_el_motivo(self):
        (self.project / "scripts" / "nuevo.py").write_text("OPENCODE_cliente = 1\n", encoding="utf-8")
        (self.project / "scripts" / "frontera.txt").write_text(
            "R2 scripts/base_marca.py:opencode  # BASE\n"
            "R2 scripts/nuevo.py:opencode  # SinTicket\n", encoding="utf-8")
        head = self._commit("deuda nueva")
        with self.assertRaisesRegex(ValueError, "sin OK del dueño"):
            dw_registro._exigir_frontera(str(self.project), self.base, head)
        with self.assertRaisesRegex(ValueError, "sin OK del dueño"):
            dw_registro._exigir_frontera(str(self.project), self.base, head,
                                         motivo="refactor de prueba")
        dw_registro._exigir_frontera(str(self.project), self.base, head,
                                     motivo="OK del dueño M-1234: acepto la deuda")


if __name__ == "__main__":
    unittest.main()
