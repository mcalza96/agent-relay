"""FRONTERA-UNICA: la frontera se cumple sola, con deuda que solo achica.

Una función (`frontera.violaciones`) recorre el árbol; el test exige que la
deuda de `frontera.txt` y las violaciones coincidan en los dos sentidos, y que
`crece` no permita subir deuda sin el OK del dueño. Todo con tempdirs: ni un
subproceso, ni red, ni la gestión real.
"""
from __future__ import annotations

import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
RAIZ = HERE.parents[1]
sys.path.insert(0, str(HERE.parent))
import frontera  # noqa: E402
import tests  # noqa: E402
from dw import registro as dw_registro  # noqa: E402
from integracion import integracion  # noqa: E402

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

    def test_cabe_en_el_presupuesto_de_candados_globales(self):
        inicio = time.perf_counter()
        frontera.violaciones(RAIZ)
        segundos = time.perf_counter() - inicio
        print(f"\n[frontera] {segundos:.2f}s de {tests.TOPE_GLOBALES_S:.1f}s")
        self.assertLess(segundos, tests.TOPE_GLOBALES_S)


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
        self._git("init", "-qb", "main")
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
