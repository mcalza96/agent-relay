"""Candado FRONTERA-CERO-CIERRE: la regla ve rutas por partes y cargas por ruta.

Rojos sin el fix: (a) `os.path.join(..., "adapters", ...)` en el núcleo no
violaba R1; (b) `spec_from_file_location` hacia `scripts/` desde un adapter no
violaba R3; (c) un directorio nuevo con solo `harness.py` no era descubierto por
`roles` (buscaba `wake.py`); (d) `dw/cierre.py` nombraba `puerto` sin definirlo
tras preguntarle la ruta (M-4870). Ninguna aserión se relaja: los casos sintéticos
siguen siendo rojos con la regla vieja.
"""

AFINIDAD = "arbol"  # el gate junta a los consumidores del árbol en un worker

import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
RAIZ = HERE.parents[3]

import arbol_real  # noqa: E402
import gate.boundary as frontera  # noqa: E402
import harness as puerto  # noqa: E402
import core.roles as roles  # noqa: E402

CANDADO_GLOBAL = True


def _arbol(raiz: Path) -> Path:
    """Esqueleto mínimo: el puerto y la regla son propios (exentos de R1)."""
    for rel in ("scripts/harness.py", "scripts/gate/boundary.py"):
        destino = raiz / rel
        destino.parent.mkdir(parents=True, exist_ok=True)
        destino.write_text("", encoding="utf-8")
    return raiz / "adapters"


class FronteraCeroCierreTest(unittest.TestCase):
    def test_r1_ve_el_literal_adapters_compuesto_por_partes(self):
        """R1: `"adapters"` como componente de ruta del núcleo, sin `adapters/`."""
        with tempfile.TemporaryDirectory() as tmp:
            raiz = _arbol(Path(tmp))
            nucleo = raiz.parent / "scripts" / "worktree" / "state.py"
            nucleo.parent.mkdir(parents=True, exist_ok=True)
            nucleo.write_text(
                'import os\n'
                'RUTA = os.path.join(os.path.dirname(__file__), "adapters", "x")\n',
                encoding="utf-8")
            v = frontera.violaciones(raiz.parent)
            self.assertIn(("R1", "scripts/worktree/state.py", "adapters"), v)

    def test_r3_ve_la_carga_por_ruta_de_un_modulo_del_nucleo(self):
        """R3: el adapter no carga `scripts/archivo_sesiones.py` por ruta."""
        with tempfile.TemporaryDirectory() as tmp:
            raiz = _arbol(Path(tmp))
            (raiz.parent / "scripts" / "archivo_sesiones.py").write_text("x = 1\n", encoding="utf-8")
            adapter = raiz / "nuevo" / "harness.py"
            adapter.parent.mkdir(parents=True)
            adapter.write_text(
                'import importlib.util as _ilu\n'
                'spec = _ilu.spec_from_file_location(\n'
                '    "mod", "../../scripts/archivo_sesiones.py")\n',
                encoding="utf-8")
            v = frontera.violaciones(raiz.parent)
            self.assertIn(("R3", "adapters/nuevo/harness.py", "archivo_sesiones"), v)
            # El puerto sigue siendo la única carga permitida desde un adapter.
            (raiz / "otro" / "harness.py").parent.mkdir(parents=True)
            (raiz / "otro" / "harness.py").write_text(
                'import importlib.util as _ilu\n'
                'spec = _ilu.spec_from_file_location("p", "../../scripts/harness.py")\n',
                encoding="utf-8")
            v = frontera.violaciones(raiz.parent)
            self.assertFalse(any(r == "R3" and p == "adapters/otro/harness.py"
                                 for r, p, _ in v), v)

    def test_adapter_minimo_sin_wake_lo_descubren_puerto_y_roles(self):
        """Un directorio con solo `harness.py` basta: sin `wake.py`."""
        with tempfile.TemporaryDirectory() as tmp:
            base = _arbol(Path(tmp)) / "minimo"
            base.mkdir(parents=True)
            (base / "harness.py").write_text(
                "MARCAS = ()\ndef crear(root): pass\n", encoding="utf-8")
            self.assertFalse((base / "wake.py").exists())
            self.assertIn("minimo", puerto.adaptadores(str(base.parent)))
            self.assertIn("minimo", roles.harnesses_conocidos(str(base.parent)))
            self.assertIn("minimo", frontera._familias(base.parent.parent))

    def test_cierre_exige_capacidades_con_puerto_definido(self):
        """`dw/cierre.py` usa `puerto` después de pasar el early return (M-4870)."""
        from worktree import close as dw_cierre

        fuente = "def exigir_capacidades_nuevas(base, head, adapters, renombres): pass\n"
        respuestas = {"show": fuente, "ls-tree": "", "diff": "", "merge-base": "base"}

        def falso_git(project, comando, *args, **kwargs):
            return respuestas[comando]

        with mock.patch.object(dw_cierre, "git", side_effect=falso_git), \
             mock.patch.object(puerto, "exigir_capacidades_nuevas") as exigir:
            self.assertIsNone(
                dw_cierre._exigir_capacidades_harness("/repo", "base", "head"))
            exigir.assert_called_once()

    def test_arbol_real_sin_deuda_ni_violacion_de_r1_o_r3(self):
        """Las dos reglas entraron en cero: sin entradas nuevas de deuda."""
        deuda = frontera.parse_deuda((RAIZ / "scripts" / "frontera.txt").read_text(encoding="utf-8"))
        self.assertEqual([k for k in deuda if k[0] in ("R1", "R3")], [])
        self.assertEqual([v for v in arbol_real.violaciones_reales()
                          if v[0] in ("R1", "R3")], [])


if __name__ == "__main__":
    unittest.main()
