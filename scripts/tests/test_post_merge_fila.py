"""POST-MERGE-FILA R2: caché en un solo punto, fallos con nombre y log del hijo.

Unitarios con dobles: ni un proceso real (git, el gate y el Popen son dobles).
"""
import ast
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from dw import cierre as dw_cierre, gate as dw_gate  # noqa: E402

CANDADO_GLOBAL = True  # AST de scripts/dw


class PostMergeFilaTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.base = Path(temporal.name)
        self.comunes = self.base / "comunes"
        self.comunes.mkdir()
        self.proyecto = "/tmp/proyecto-falso"  # git es doble: no se toca

    def _git_doble(self):
        def git(*args):
            if args[2].endswith("^{tree}"):
                return "ARBOL"
            if "--git-common-dir" in args:
                return str(self.comunes)
            raise AssertionError(f"git inesperado: {args}")
        return git

    @contextlib.contextmanager
    def _gate_dobles(self, filas):
        with patch.multiple(dw_gate, git=self._git_doble(), _commit=lambda *_: "TIP",
                            _carga_1m=lambda: 0.0,
                            _registrar_gate=lambda p, f: filas.append(f)):
            yield

    def test_cache_verde_deja_una_fila_cache_con_la_etapa_pedida(self):
        # Candado 1: la fila la escribe el gate, no el post-merge.
        (self.comunes / "scrum-gate-verde").write_text("ARBOL\n")
        filas = []
        with self._gate_dobles(filas), patch.object(
                dw_gate, "_verificar_gate", side_effect=AssertionError("no debe correr")):
            self.assertEqual(dw_gate.gate_main_post_merge(
                self.proyecto, "SHA", ticket="T-1", pr=7), "ok")
        self.assertEqual(len(filas), 1)
        fila = filas[0]
        self.assertEqual((fila["resultado"], fila["etapa"], fila["gate_base"]),
                         ("cache", "main-post-merge", "SHA"))
        self.assertEqual((fila["sha"], fila["tree"]), ("TIP", "ARBOL"))

    def test_suite_roja_sin_junit_deja_fallos_con_nombre(self):
        # Candado 3: el hijo anidado (Ran 1) no contamina el diagnóstico del principal (Ran 2).
        salida = ("FAIL: test_hijo (test_hijo.Test)\n"
                  "Ran 1 test in 0.001s\nFAILED (failures=1)\n"
                  "FAIL: test_rompe (test_mod.TestCase)\n"
                  "Ran 2 tests in 0.002s\nFAILED (failures=1)\n")
        filas = []
        with self._gate_dobles(filas), \
             patch.object(dw_gate, "_verificar_gate",
                          return_value=(1, (None, ["sin junit"]), salida)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()), \
             self.assertRaises(ValueError):
            dw_gate.gate(self.proyecto, "SHA", ticket="T-1", pr=7)
        fila = filas[-1]
        self.assertNotIn("junit", fila)
        self.assertEqual(fila["fallos"], ["FAIL: test_rompe (test_mod.TestCase)"])
        self.assertIn("test_rompe", fila["fallos"][0])

    def test_un_solo_chequeo_de_cache_en_dw(self):
        # Candado 2: una sola cadena "scrum-gate-verde" en scripts/dw/.
        dw = Path(dw_gate.__file__).parent
        hallados = [(r.name, n.lineno) for r in dw.glob("*.py")
                    for n in ast.walk(ast.parse(r.read_text(encoding="utf-8")))
                    if isinstance(n, ast.Constant) and n.value == "scrum-gate-verde"]
        self.assertEqual(len(hallados), 1, hallados)

    def test_lanzador_encola_post_merge_y_vuelve_con_el_pedido(self):
        # GATE-COLA: ya no hay hijo detached ni log; encola el post-merge
        # (prioridad mas baja) y vuelve de inmediato con el pedido.
        pedido = {"id": "G-3", "tipo": "post-merge"}
        with patch("gate_cola.encolar", return_value=pedido) as encolar, \
             patch.object(dw_cierre.subprocess, "Popen",
                          side_effect=AssertionError("sin hijo detached")):
            r = dw_cierre._lanzar_main_post_merge(self.proyecto, "SHA", "T-1", 7,
                                                 "/tmp/buzon", "PM-test")
        self.assertIs(r, pedido)
        _args, kw = encolar.call_args
        self.assertEqual(kw["tipo"], "post-merge")
        self.assertEqual((kw["sha"], kw["ticket"], kw["pr"], kw["quien"],
                          kw["etapa"], kw["root"]),
                         ("SHA", "T-1", 7, "PM-test", "main-post-merge", "/tmp/buzon"))


if __name__ == "__main__":
    unittest.main()
