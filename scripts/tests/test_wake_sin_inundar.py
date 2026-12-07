"""WAKE-SIN-INUNDAR: the bridge module must not break the by-path resolver.

The four block-notice cases moved to the engine (RUST-54 R3, owner decision):
`crates/relay-engine/tests/despertar.rs` pins them. This file keeps the
sixth lock: the `KeyError '_lanzar_nucleo_por_ruta'` that triggered the
29-11 flood when `scripts/lanzar.py` became a bridge.
"""
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))

import core.paths  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402


class LanzarPorRutaConPuenteTest(unittest.TestCase):
    """El KeyError del 29-11: cargar el puente `lanzar.py` bajo un nombre
    ausente de `core.layout.MODULES` (`alias(__name__)` → `MODULES[viejo]`)."""

    def test_06_puente_no_rompe_el_resolutor_por_ruta(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        (base / "scripts" / "dw").mkdir(parents=True)
        (base / "scripts" / "launcher").mkdir(parents=True)
        (base / "scripts" / "lanzar.py").write_text(
            "from core.bridge import alias; alias(__name__)\n", encoding="utf-8")
        (base / "scripts" / "launcher" / "launch.py").write_text(
            "import sys\nMARCA = 'destino-movido'\n"
            "sys.modules['lanzar'] = sys.modules[__name__]\n", encoding="utf-8")
        previos = {n: sys.modules.get(n) for n in ("lanzar", dw_nucleo._LANZAR_NOMBRE)}
        self.addCleanup(self._restaura, previos)
        with mock.patch.object(core.paths, "SCRIPTS", base / "scripts"), \
                mock.patch.object(core.paths, "REPO", base), \
                mock.patch.object(dw_nucleo, "__file__", str(base / "scripts/worktree/state.py")):
            modulo = dw_nucleo.lanzar_modulo()
        self.assertEqual(getattr(modulo, "MARCA", None), "destino-movido")
        self.assertIs(sys.modules[dw_nucleo._LANZAR_NOMBRE], modulo)

    @staticmethod
    def _restaura(previos):
        for nombre, modulo in previos.items():
            if modulo is None:
                sys.modules.pop(nombre, None)
            else:
                sys.modules[nombre] = modulo


if __name__ == "__main__":
    unittest.main()
