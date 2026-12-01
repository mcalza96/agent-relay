"""PATRONES-DISPERSOS R1: el detector agrupa las 4 grafías de main y no marca
un literal que vive en un solo archivo.

Unitario puro (D-QT8): cloud temporal en memoria, sin git ni subprocesos.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, os.path.dirname(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import observe.patrones as patrones  # noqa: E402


GRAFIAS_MAIN = {
    "refs/heads/main",
    "refs/remotes/origin/main",
    "origin/main",
    "main",
}


class PatronesTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="patrones-")
        self.addCleanup(temporal.cleanup)
        self.raiz = Path(temporal.name).resolve()
        (self.raiz / "scripts").mkdir()
        (self.raiz / "adapters").mkdir()
        # Cuatro archivos de producción, una grafía distinta en cada uno.
        for nombre, grafia in zip(
            ("scripts/a.py", "scripts/b.py", "scripts/c.py", "adapters/d.py"),
            sorted(GRAFIAS_MAIN),
        ):
            (self.raiz / nombre).write_text(f"MAIN = {grafia!r}\n", encoding="utf-8")

    def test_encuentra_las_cuatro_grafias_de_main_como_un_solo_patron(self):
        encontrados = patrones.detectar(self.raiz)
        principales = [p for p in encontrados
                       if p.tipo == "literal" and p.concepto == "main"]
        self.assertEqual(len(principales), 1)
        self.assertEqual(set(principales[0].grafias), GRAFIAS_MAIN)
        self.assertGreaterEqual(principales[0].archivos, 4)

    def test_no_marca_un_literal_que_aparece_en_un_solo_archivo(self):
        (self.raiz / "scripts" / "unico.py").write_text(
            "CLAVE = 'unicornio_unico'\n", encoding="utf-8")
        encontrados = patrones.detectar(self.raiz)
        self.assertFalse(any("unicornio_unico" in p.grafias for p in encontrados))

    def test_main_ya_tiene_primitiva_y_no_sale_como_pendiente(self):
        self.assertTrue(patrones.es_conocida("main"))
        encontrados = patrones.detectar(self.raiz)
        texto = patrones.formatear(encontrados, self.raiz, 5, todo=True)
        bloque_pendientes = texto.split("== YA PRIMITIVIZADOS")[0]
        self.assertNotIn("[literal] main |", bloque_pendientes)
        self.assertIn("[literal] main |", texto)


if __name__ == "__main__":
    unittest.main()
