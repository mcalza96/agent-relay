"""LANZAR-POR-RUTA: el lanzador se resuelve por ruta, nunca por nombre.

Unitario: sin procesos, sin red y sin gestion real. El modulo canonico se
resuelve al importar este archivo, igual que lo hace cualquier sitio del
nucleo: asi `sys.modules["lanzar"]` ya apunta a `scripts/lanzar.py` cuando los
tests de lanzar importan por nombre despues de este modulo.
"""
import os
import re
import sys
import tempfile
import types
import unittest
from pathlib import Path

CANDADO_GLOBAL = True

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))

from worktree import state as nucleo  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

LANZAR = nucleo.lanzar_modulo()  # por ruta: registra la copia canonica


class LanzarPorRutaTest(unittest.TestCase):
    def test_sombra_no_cambia_el_modulo(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "lanzar.py").write_text("X = 'señuelo'\n", encoding="utf-8")
            sys.path.insert(0, tmp)
            try:
                modulo = nucleo.lanzar_modulo()
            finally:
                sys.path.remove(tmp)
        objetivo = os.path.realpath(str(script("lanzar")))
        self.assertEqual(os.path.realpath(modulo.__file__), objetivo)
        self.assertEqual(modulo.qdir_of("/tmp/buzon"), os.path.join("/tmp/buzon", ".lanzar"))
        self.assertIs(sys.modules["lanzar"], modulo)

    def test_sin_import_por_nombre_desnudo(self):
        patron = re.compile(r"^\s*(?:from lanzar import|import lanzar)\b", re.MULTILINE)
        hallados = []
        for ruta in sorted(SCRIPTS.rglob("*.py")):
            rel = ruta.relative_to(SCRIPTS).as_posix()
            if rel.startswith("tests/") or rel == "lanzar.py":
                continue
            coincidencia = patron.search(ruta.read_text(encoding="utf-8"))
            if coincidencia is not None:
                hallados.append((rel, coincidencia.group(0).strip()))
        self.assertEqual(hallados, [])

    def test_helper_reusa_el_modulo_cargado(self):
        self.assertIs(nucleo.lanzar_modulo(), LANZAR)
        previo = sys.modules.get("lanzar")
        try:
            cargado = types.ModuleType("lanzar")
            cargado.__file__ = str(script("lanzar"))  # mismo archivo, por __file__
            cargado.MARCA = "ya estaba cargado"
            sys.modules["lanzar"] = cargado
            self.assertIs(nucleo.lanzar_modulo(), cargado)
            self.assertIs(sys.modules["lanzar"], cargado)
        finally:
            sys.modules["lanzar"] = previo


if __name__ == "__main__":
    unittest.main()
