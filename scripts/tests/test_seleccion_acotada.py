"""GATE-SELECCION-ACOTADA: la entrega corre los tests que alcanzan lo tocado, no el 98%.

Causa medida (2026-12-04, PANEL-USD-MES `eb6e73fa`: 3 archivos tocados,
620/630 módulos elegidos = 98,4 %): el grafo de imports fundía en un solo nodo
todos los .py con el mismo stem de paquetes distintos (`core/thresholds.py` y
`observe/dream_parts/thresholds.py`; `worktree/state.py` y
`dream_parts/state.py`; los 5 `harness.py`; cada `__init__.py`). Todo test que
importaba el homónimo inocente (`mailbox.py` importa `core.thresholds`, que
nunca alcanza `pulse`) heredaba las vías del homónimo acoplado
(`dream_parts/thresholds.py` importa `observe.pulse`): 463/620 por cierre
transitivo, vías `mailbox → thresholds → pulse`, `runner → thresholds → pulse`,
`worktree_fixture → state → observe → pulse`. La selección no discriminaba.

N = 35 % (medición punto 3.1 del reporte: tras el arreglo, el peor de 3
entregas reales queda en 29,8 % de los módulos; margen al alza por deriva del
árbol): un cambio de 1 archivo de `observe/` no selecciona más de N %.

Todo con `git` doble y árbol en memoria: sin suite, sin red, sin procesos.
"""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

AQUI = Path(__file__).resolve().parent
sys.path.insert(0, str(AQUI.parent))
from gate import runner as dw_gate  # noqa: E402

N_PORCIENTO = 35


def _arbol(n_masa=96, n_directos=4):
    """Un `pulso.py` acoplado con homónimo inocente, como thresholds/state."""
    arbol = {
        "scripts/umbrales.py": "import json\n",          # homónimo inocente
        "scripts/observe/umbrales.py": "import pulso\n",  # homónimo acoplado
        "scripts/observe/pulso.py": "VALOR = 1\n",        # el cambiado (1 archivo de observe/)
        "scripts/nucleo.py": "import umbrales\n",        # helper que importa el inocente
        "scripts/tests/__init__.py": "",
    }
    for i in range(n_masa):
        arbol[f"scripts/tests/test_masa_{i:02d}.py"] = "import nucleo\n"
    for i in range(n_directos):
        arbol[f"scripts/tests/test_pulso_{i:02d}.py"] = "import observe.pulso\n"
    return arbol


class SeleccionAcotadaTest(unittest.TestCase):
    """`_modulos_afectados` sobre un árbol falso servido por `git` doble."""

    ARBOL = _arbol()
    DIF = ["scripts/observe/pulso.py"]

    def _git(self, project, *args):
        if args[0] == "diff":
            return "\n".join(self.DIF) + "\n"
        if args[0] == "ls-tree":
            return "\n".join(self.ARBOL) + "\n"
        if args[0] == "show":
            return self.ARBOL[args[1].split(":", 1)[1]]
        raise AssertionError(f"git inesperado: {args!r}")

    def seleccion(self):
        from core import receipt_contract as contrato

        with patch.object(dw_gate, "git", side_effect=self._git), \
             patch.object(dw_gate._seleccion, "_lote_cat_file",
                          side_effect=ValueError("git doble: sin cat-file")), \
             patch.object(contrato, "compartidos", return_value=set()):
            modulos, motivo = dw_gate._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        return modulos

    def test_el_que_importa_lo_tocado_entra(self):
        modulos = self.seleccion()
        for i in range(4):
            self.assertIn(f"test_pulso_{i:02d}", modulos)

    def test_el_homonimo_inocente_no_arrastra_a_la_masa(self):
        # El helper importa el homónimo inocente (scripts/umbrales.py, sin
        # vías a pulso): fundir stems lo elegía igual que al acoplado.
        self.assertEqual(self.seleccion(),
                         [f"test_pulso_{i:02d}" for i in range(4)])

    def test_un_observe_acota_al_N_porciento(self):
        modulos = self.seleccion()
        total = sum(1 for r in self.ARBOL
                    if r.startswith("scripts/tests/") and Path(r).name.startswith("test"))
        self.assertLessEqual(100 * len(modulos) / total, N_PORCIENTO)


class AnclaNoPythonTest(unittest.TestCase):
    """Un cambiado no-Python no nombra ningún módulo (RUST-IDIOMA 1ff61d96).

    `crates/.../main.rs` (stem `main`) elegía a todos los importadores del
    .py intacto `core/main.py`. Solo los .py tocados son anclas; los crates
    entran por la regla del puente (RUST-22), no por el stem.
    """

    ARBOL = {
        "scripts/core/main.py": "X = 1\n",
        "scripts/tests/__init__.py": "",
        "scripts/tests/test_main.py": "import core.main\n",
    }
    DIF = ["crates/demo/src/main.rs"]

    def seleccion(self):
        from core import receipt_contract as contrato

        def git(project, *args):
            if args[0] == "diff":
                return "\n".join(self.DIF) + "\n"
            if args[0] == "ls-tree":
                return "\n".join(self.ARBOL) + "\n"
            if args[0] == "show":
                return self.ARBOL[args[1].split(":", 1)[1]]
            raise AssertionError(f"git inesperado: {args!r}")

        with patch.object(dw_gate, "git", side_effect=git), \
             patch.object(dw_gate._seleccion, "_lote_cat_file",
                          side_effect=ValueError("git doble: sin cat-file")), \
             patch.object(contrato, "compartidos", return_value=set()):
            modulos, motivo = dw_gate._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        return modulos

    def test_main_rs_no_elige_al_importador_de_main_py(self):
        self.assertEqual(self.seleccion(), [])


if __name__ == "__main__":
    unittest.main()
