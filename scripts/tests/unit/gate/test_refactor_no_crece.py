"""REFACTOR-NO-CRECE: un archivo con entrada R5 emite su violación aunque esté
bajo el tope, para que el refactor que lo reparte vea el crecimiento.

Rojo sin el fix: con `R5 scripts/a.py:10` y `a.py` de 11 líneas no había
violación. Todo con tempdirs: ni un subproceso, ni red, ni la gestión real.
"""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
import gate.boundary as frontera  # noqa: E402

CANDADO_GLOBAL = True


class RefactorNoCreceTest(unittest.TestCase):
    def _arbol(self, lineas: int, deuda: str):
        temp = tempfile.TemporaryDirectory()
        raiz = Path(temp.name)
        (raiz / "scripts").mkdir()
        (raiz / "scripts" / "a.py").write_text("x = 1\n" * lineas, encoding="utf-8")
        (raiz / "scripts" / "frontera.txt").write_text(deuda, encoding="utf-8")
        return temp, raiz

    def _conciliar(self, raiz):
        deuda = frontera.parse_deuda(
            (raiz / "scripts" / "frontera.txt").read_text(encoding="utf-8"))
        return frontera.conciliar(deuda, frontera.violaciones(raiz))

    def test_entrada_bajo_tope_emite_violacion_con_conteo_actual(self):
        """Rojo sin el fix: entrada :10, 11 líneas, tope 1000 -> violación :11."""
        temp, raiz = self._arbol(11, "R5 scripts/a.py:10  # REFACTOR\n")
        with temp:
            self.assertIn(("R5", "scripts/a.py", "11"), frontera.violaciones(raiz))
            faltan, muertas = self._conciliar(raiz)
            # REGLAS-COMO-TESTS: el detalle lleva la receta del registro (R5).
            receta = frontera.ensenanza("R5")
            esperado = f"11  — {receta}" if receta else "11"
            self.assertEqual(faltan, [("R5", "scripts/a.py", esperado)])
            self.assertEqual(muertas, [])

    def test_conteo_igual_al_congelado_no_emite_ni_muerta(self):
        """En 10 líneas la entrada calza: ni violación sin deuda ni muerta."""
        temp, raiz = self._arbol(10, "R5 scripts/a.py:10  # REFACTOR\n")
        with temp:
            self.assertEqual(self._conciliar(raiz), ([], []))

    def test_sin_entrada_bajo_tope_no_emite(self):
        """Sin entrada y bajo el tope sigue sin emitir nada, igual que hoy."""
        temp = tempfile.TemporaryDirectory()
        with temp:
            raiz = Path(temp.name)
            (raiz / "scripts").mkdir()
            (raiz / "scripts" / "a.py").write_text("x = 1\n" * 10, encoding="utf-8")
            (raiz / "scripts" / "frontera.txt").write_text(
                "# sin entradas\n", encoding="utf-8")
            self.assertFalse(any(r == "R5" for r, _, _ in frontera.violaciones(raiz)))
