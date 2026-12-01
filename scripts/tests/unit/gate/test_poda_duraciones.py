#!/usr/bin/env python3
"""PODA-DURACIONES: el JSONL de duraciones conserva solo la ventana por test.

Candado rojo-sin-fix y determinista: 3 tests con 20 corridas cada uno (60
líneas) se recortan a 15 y `frontera.historial_duraciones` devuelve lo mismo
que antes. Decisión del dueño 2026-11-26: lo recortado se DESCARTA, sin archivo
mensual `duraciones-tests-AAAA-MM.jsonl`.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parents[2]

import board.archive as archivar  # noqa: E402
import gate.boundary as frontera  # noqa: E402

TESTS = ("scripts/tests/test_a.py::A.test_uno",
         "scripts/tests/test_a.py::A.test_dos",
         "scripts/tests/test_b.py::B.test_tres")
MENSAJE = (f"{frontera.DURACIONES}: 45 líneas recortadas "
           f"(60 → 15, ventana {frontera.VENTANA_TEST})")


class PodaDuracionesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.repo = base / "repo"
        self.repo.mkdir()
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.ruta = self.gestion / ".sesiones" / frontera.DURACIONES
        self.ruta.parent.mkdir(parents=True)
        env = mock.patch.dict(os.environ, {"SCRUM_GESTION": str(self.gestion)})
        env.start()
        self.addCleanup(env.stop)
        self._escribir()

    def _escribir(self):
        """20 corridas por test, con ms crecientes para identificar la ventana."""
        lineas = [json.dumps({"id": id_test, "ms": n + 1}, ensure_ascii=False)
                  for id_test in TESTS for n in range(20)]
        self.ruta.write_text("\n".join(lineas) + "\n", encoding="utf-8")

    def _lineas(self):
        return self.ruta.read_text(encoding="utf-8").splitlines()

    def test_recorte_deja_la_ventana_y_el_historial_igual(self):
        antes = self._lineas()
        historial = frontera.historial_duraciones(self.ruta)
        self.assertEqual(len(antes), 60)
        self.assertEqual({k: len(v) for k, v in historial.items()},
                         {id_test: frontera.VENTANA_TEST for id_test in TESTS})

        self.assertEqual(archivar.duraciones(str(self.repo)), [MENSAJE])

        despues = self._lineas()
        self.assertEqual(len(despues), 15)
        self.assertEqual(frontera.historial_duraciones(self.ruta), historial)
        for id_test in TESTS:
            self.assertEqual(
                [f["ms"] for f in (json.loads(l) for l in despues)
                 if f["id"] == id_test],
                list(range(21 - frontera.VENTANA_TEST, 21)))
        # Lo recortado se descarta: no aparece ningún archivo mensual.
        self.assertEqual(sorted(p.name for p in self.ruta.parent.iterdir()
                                if p.name.startswith("duraciones-tests")),
                         [frontera.DURACIONES])

    def test_segunda_pasada_y_dry_run_no_tocan_nada(self):
        self.assertEqual(archivar.duraciones(str(self.repo)), [MENSAJE])
        una_vez = self.ruta.read_text(encoding="utf-8")
        self.assertEqual(archivar.duraciones(str(self.repo)), [])
        self.assertEqual(archivar.duraciones(str(self.repo), dry=True), [])
        self.assertEqual(self.ruta.read_text(encoding="utf-8"), una_vez)

    def test_archive_recorta_sin_archivo_mensual(self):
        self.assertEqual(archivar.archive(str(self.repo)), [MENSAJE])
        self.assertEqual(len(self._lineas()), 15)
        self.assertEqual(sorted(p.name for p in self.ruta.parent.iterdir()
                                if p.name.startswith("duraciones-tests")),
                         [frontera.DURACIONES])


if __name__ == "__main__":
    unittest.main()
