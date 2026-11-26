"""Candados LICENCIA-AGPL (ticket LICENCIA-AGPL).

Cuatro comprobaciones: texto oficial de la AGPL en LICENSE, frontmatter de
SKILL.md, ausencia de la declaración anterior y CONTRIBUTING.md con DCO.
"""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent

# El recorrido mira todo el árbol, incluidos tests/ y scripts/: se declara
# global para que el gate incremental lo corra siempre (test_gate_globales).
CANDADO_GLOBAL = True

# El patrón se arma por partes: escrito seguido, el propio test aparecería en
# el recorrido del candado 3 y lo rompería.
PATRON = re.compile(
    "licen" + "[cs]ia " + "\\[MIT\\]" + "|"
    + "license" + ": " + "MIT",
    re.IGNORECASE,
)


def buscar_declaracion():
    """Único punto que recorre el árbol, fuera del test (frontera T1)."""
    encontrados = []
    for ruta in ROOT.rglob("*"):
        if not ruta.is_file() or ".git" in ruta.parts:
            continue
        try:
            texto = ruta.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        if PATRON.search(texto):
            encontrados.append(str(ruta.relative_to(ROOT)))
    return encontrados


class LicenciaAgpl(unittest.TestCase):
    def test_1_license_texto_oficial(self):
        texto = (ROOT / "LICENSE").read_text(encoding="utf-8")
        self.assertIn("GNU AFFERO GENERAL PUBLIC LICENSE", texto)
        self.assertIn("Version 3, 19 November 2007", texto)
        self.assertTrue(texto.startswith(
            "agent-relay — Copyright (C) 2026 Marcelo Calzadilla\n"
            "SPDX-License-Identifier: AGPL-3.0-only\n"),
            "LICENSE debe arrancar con el encabezado del ticket")

    def test_2_frontmatter_skill(self):
        texto = (ROOT / "SKILL.md").read_text(encoding="utf-8")
        self.assertIn("license: AGPL-3.0-only", texto.split("---", 2)[1])

    def test_3_sin_declaracion_anterior(self):
        encontrados = buscar_declaracion()
        self.assertEqual(encontrados, [],
                         "declaración de licencia anterior: " + ", ".join(encontrados))

    def test_4_contributing_dco(self):
        ruta = ROOT / "CONTRIBUTING.md"
        self.assertTrue(ruta.exists(), "falta CONTRIBUTING.md")
        self.assertIn("Signed-off-by", ruta.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
