#!/usr/bin/env python3
"""JUNIT-TABLA: las claves de .scrum.toml cuentan igual en la raíz y bajo [project].

2026-11-26 17:22 (M-4228): JUNIT-OBLIGATORIO (PR 479) dejó rojos todos los gates de
costos con «gate sin junit», aunque costos declara `junit` en su .scrum.toml. Lo
declara bajo `[project]`, donde gestion.py siempre leyó `gate` y `gestion`, pero
`contrato.leer` solo miraba la raíz.

Candados:
1. `junit` bajo [project]: la capacidad resultados queda declarada.
2. Una clave en la raíz gana a la misma clave bajo [project].
"""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../.."))
from dw import contrato  # noqa: E402


class JunitTablaTest(unittest.TestCase):
    def proyecto(self, texto):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        with open(os.path.join(tmp.name, ".scrum.toml"), "w", encoding="utf-8") as f:
            f.write(texto)
        return tmp.name

    def test_junit_bajo_project_declara_resultados(self):
        p = self.proyecto('[project]\ngate = "x"\njunit = ".gate/junit.xml"\n')
        self.assertEqual(contrato.matriz(p)["resultados"]["estado"], "declarada")

    def test_la_raiz_gana_a_project(self):
        p = self.proyecto('junit = "raiz.xml"\n[project]\njunit = "tabla.xml"\n')
        self.assertEqual(contrato.leer(p)["junit"], "raiz.xml")


if __name__ == "__main__":
    unittest.main()
