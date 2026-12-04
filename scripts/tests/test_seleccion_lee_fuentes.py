"""SELECCION-LEE-FUENTES: la selección incremental elige tests que leen un .py por ruta.

Candados rojos sobre 46dbd593: `_modulos_afectados` solo veía imports, así que
`test_recibos_vigentes` (lee `dw/lineas.py` por ruta) se saltó en G-1226 y cayó en
G-1233. Todo con `git` doble y un árbol en memoria: sin procesos ni red.
"""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

from core import paths as _paths

AQUI = Path(__file__).resolve().parent
RAIZ = AQUI.parent.parent
sys.path.insert(0, str(AQUI.parent))
from gate import runner as dw_gate  # noqa: E402

ADAPTER = "adapters/gate/python_unittest.py"


def _reales(*rutas):
    """Contenido real de los .py del repo, como en SeleccionDevWorktreeTest.setUp."""
    return {r: (RAIZ / r).read_text(encoding="utf-8") for r in rutas}


class SeleccionLeeFuentesTest(unittest.TestCase):
    """`_modulos_afectados` sobre un árbol falso servido por `git` doble."""

    def setUp(self):
        self.arbol = {
            ADAPTER: (AQUI / "test_seleccion_lee_fuentes.py").read_text(encoding="utf-8"),
            "scripts/mod_a.py": "x = 1\n",
            "scripts/worktree/lines.py": "x = 1\n",
            "scripts/tests/__init__.py": "",
            "scripts/tests/test_a.py": "import mod_a\n",
        }

    def seleccion(self, *cambiados):
        from core import receipt_contract as contrato

        def git(project, *args):
            if args[0] == "diff":
                return "\n".join(cambiados) + "\n"
            if args[0] == "ls-tree":
                return "\n".join(self.arbol) + "\n"
            if args[0] == "show":
                return self.arbol[args[1].split(":", 1)[1]]
            raise AssertionError(f"git inesperado: {args!r}")

        with patch.object(dw_gate, "git", side_effect=git), \
             patch.object(contrato, "compartidos", return_value=set()):
            modulos, motivo = dw_gate._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        return modulos

    def test_ruta_literal_elige_el_test_que_la_lee(self):
        ruta_rel = _paths.script("dw.lineas").relative_to(_paths.SCRIPTS).as_posix()
        self.arbol["scripts/tests/test_lee.py"] = (
            'RAIZ = Path(__file__).parent.parent\n'
            f'TEXTO = (RAIZ / "{ruta_rel}").read_text()\n')
        self.assertIn("test_lee", self.seleccion("scripts/worktree/lines.py"))

    def test_caso_pr_614_linea_derivada(self):
        # `test_linea_derivada` lee `worktree/lines.py` por ruta (candado de
        # texto sobre los módulos que tocan líneas): cambia `lines.py` y la
        # selección incremental lo elige, igual que al retirado
        # `test_recibos_vigentes` (RUST-25: ningún test vivo lee como dato un
        # archivo que el ticket borra, G-2756).
        # `test_status_un_recorrido` se movió a unit/sweep/: se lee de su ruta
        # nueva, pero la clave del árbol falso sigue en la raíz para fijar el nombre.
        self.arbol["scripts/tests/test_linea_derivada.py"] = (
            RAIZ / "scripts/tests/unit/sweep/test_linea_derivada.py").read_text(encoding="utf-8")
        self.arbol["scripts/tests/test_status_un_recorrido.py"] = (
            RAIZ / "scripts/tests/unit/sweep/test_status_un_recorrido.py").read_text(encoding="utf-8")
        modulos = self.seleccion("scripts/worktree/lines.py")
        self.assertIn("test_linea_derivada", modulos)
        self.assertIn("test_status_un_recorrido", modulos)

    def test_ruta_compuesta_anclada_se_elige_siempre(self):
        self.arbol["scripts/tests/test_carga.py"] = (
            'import os\n'
            'RUTA = os.path.join(os.path.dirname(__file__), "..", NOMBRE + ".py")\n')
        self.assertIn("test_carga", self.seleccion("scripts/mod_a.py"))

    def test_ruta_compuesta_no_anclada_no_se_elige(self):
        self.arbol["scripts/tests/test_tmp.py"] = (
            'from pathlib import Path\n'
            'Path(d, f"test_mod{i}.py").write_text("")\n')
        self.assertNotIn("test_tmp", self.seleccion("scripts/mod_a.py"))

    def test_dependencias_de_unitario(self):
        dependencias = dw_gate._seleccion._dependencias_de
        self.assertEqual(
            dependencias('import status\nR = (RAIZ / "dw/lineas.py").read_text()\n'),
            {"status", "lineas"})
        compuesto = ('import os\n'
                     'RUTA = os.path.join(os.path.dirname(__file__), "..", NOMBRE + ".py")\n')
        self.assertIn("*", dependencias(compuesto))
        self.assertEqual(dependencias("def f(:\n"), set())

    def test_compuestos_reales_se_eligen_siempre(self):
        # `test_focus` se movió a unit/core/: se lee de su ruta nueva, pero la
        # clave del árbol falso sigue en la raíz para fijar el nombre `test_focus`.
        self.arbol["scripts/tests/test_focus.py"] = (
            RAIZ / "scripts/tests/unit/core/test_focus.py").read_text(encoding="utf-8")
        self.arbol.update(_reales("scripts/tests/test_identidad_por_rol.py"))
        modulos = self.seleccion("scripts/mod_a.py")
        self.assertIn("test_focus", modulos)
        self.assertIn("test_identidad_por_rol", modulos)


if __name__ == "__main__":
    unittest.main()
