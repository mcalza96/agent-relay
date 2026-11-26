"""Candados LICENCIA-AGPL (ticket LICENCIA-AGPL).

Cuatro comprobaciones: texto oficial de la AGPL en LICENSE, frontmatter de
SKILL.md, ausencia de la declaración anterior y CONTRIBUTING.md con DCO.
"""
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent

# El patrón se arma por partes: escrito seguido, el propio test aparecería en
# el git grep del candado 3 y lo rompería.
PATRON = ("licen" + "[cs]ia " + "\\[MIT\\]" + "\\|"
          + "license" + ": " + "MIT")


def buscar_declaracion():
    """Único punto que lanza el grep, fuera del test (frontera T1)."""
    return subprocess.run(["git", "grep", "-i", PATRON], cwd=str(ROOT),
                          capture_output=True, text=True)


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
        r = buscar_declaracion()
        self.assertEqual(r.returncode, 1, r.stdout or r.stderr)

    def test_4_contributing_dco(self):
        ruta = ROOT / "CONTRIBUTING.md"
        self.assertTrue(ruta.exists(), "falta CONTRIBUTING.md")
        self.assertIn("Signed-off-by", ruta.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
