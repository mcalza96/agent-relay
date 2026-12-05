"""Candado IDENTIDAD-POR-ROL (D-26b).

1. El PO se resuelve por `roles` y el PM por el registro de líneas, nunca por
   el prefijo de su buzón: con `[roles.po] buzon = "x"` el bloque del PO sale
   para `x` y `anchor_pm` no le inventa una línea.
2. Test estructural: `pendientes.py` y `focus.py` no usan `startswith("PM-")`.
"""
import ast
import importlib.util
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.join(HERE, "..")
sys.path.insert(0, SCRIPTS)

import tests  # noqa: F401, E402 -- aísla la gestión de la máquina en los tests
from core.bridge import destino_de  # noqa: E402 -- mapa canónico viejo → nuevo
from core.paths import script  # noqa: E402 -- fuente real del módulo movido


def modulo_repo(nombre):
    """Carga el .py del repo, no el de la skill instalada (puede estar viejo)."""
    base = os.path.join(os.path.dirname(__file__), "..", *destino_de(nombre).split("."))
    ruta = os.path.abspath(base + ".py")
    spec = importlib.util.spec_from_file_location("identidad_" + nombre, ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["identidad_" + nombre] = mod
    spec.loader.exec_module(mod)
    assert os.path.abspath(mod.__file__) == ruta, mod.__file__
    return mod


focus = modulo_repo("focus")
pendientes = modulo_repo("pendientes")


class IdentidadPorRolTest(unittest.TestCase):
    def test_lectores_sin_startswith_del_prefijo(self):
        hallados = []
        for nombre in (script("pendientes"), script("focus")):
            ruta = os.path.join(SCRIPTS, nombre)
            with open(ruta, encoding="utf-8") as f:
                texto = f.read()
            arbol = ast.parse(texto, filename=ruta)
            for nodo in ast.walk(arbol):
                if (isinstance(nodo, ast.Call)
                        and isinstance(nodo.func, ast.Attribute)
                        and nodo.func.attr == "startswith"
                        and nodo.args
                        and isinstance(nodo.args[0], ast.Constant)
                        and isinstance(nodo.args[0].value, str)
                        and nodo.args[0].value.startswith("PM-")):
                    hallados.append(f"{nombre}:{nodo.lineno}: "
                                    f"startswith({nodo.args[0].value!r})")
        self.assertEqual(hallados, [])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_buzon_configurado_saca_el_bloque_del_po(self):
        with tempfile.TemporaryDirectory() as gestion:
            os.makedirs(os.path.join(gestion, ".agent-relay"))
            with open(os.path.join(gestion, ".agent-relay", "proyecto.toml"),
                      "w", encoding="utf-8") as f:
                f.write('[roles.po]\nbuzon = "x"\n')
            root = os.path.join(gestion, "inbox")
            os.makedirs(root)
            salida = pendientes.pendientes(root, "x")
            self.assertTrue(salida.startswith("PO:"), salida)
            self.assertNotIn("x:", salida)

    def test_po_por_roles_sin_linea_y_pm_por_registro_con_linea(self):
        with tempfile.TemporaryDirectory() as gestion:
            os.makedirs(os.path.join(gestion, ".agent-relay"))
            with open(os.path.join(gestion, ".agent-relay", "proyecto.toml"),
                      "w", encoding="utf-8") as f:
                f.write('[roles.po]\nbuzon = "x"\n')
            fdir = os.path.join(gestion, "focus")
            lineas = os.path.join(fdir, "lines")
            os.makedirs(lineas)
            with open(os.path.join(fdir, "PROJECT.md"), "w", encoding="utf-8") as f:
                f.write("# Proyecto\n\nobjetivo del proyecto\n")
            with open(os.path.join(lineas, "y.md"), "w", encoding="utf-8") as f:
                f.write("# Línea y\n\n**PM:** y\n**State:** active\n\nmandato de y\n")

            del_po = focus.anchor_pm(fdir, "x")
            self.assertIn("objetivo del proyecto", del_po)
            self.assertNotIn("no tiene línea", del_po)

            del_pm = focus.anchor_pm(fdir, "y")
            self.assertIn("mandato de y", del_pm)
            self.assertIn("<!-- " + os.path.join(lineas, "y.md") + " -->", del_pm)


if __name__ == "__main__":
    unittest.main()
