"""La marca del puerto es `adapter.toml`, no `harness.py` (M-1776).

Un directorio bajo `adapters/` sin `adapter.toml` no es puerto y su
contenido emite R0; uno con `hook.js` + `adapter.toml` y sin `harness.py`
sí es puerto y no emite R0. Misma marca que el núcleo nativo
(`relay_dist::entradas::adapter_mark`).
"""
from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(SCRIPTS))

import gate.boundary as frontera

HOOK_JS = '// hook del adapter (fixture)\nconsole.log("aviso");\n'
ADAPTER_TOML = 'variables_sesion = ["FAKE_SESSION_ID"]\nejecutables = ["fake"]\n'


def arbol(familias: dict[str, dict[str, str]]) -> Path:
    """Tempdir con `adapters/<fam>/<archivo>` por cada familia."""
    raiz = Path(tempfile.mkdtemp(prefix="frontera-familias-"))
    for fam, archivos in familias.items():
        base = raiz / "adapters" / fam
        base.mkdir(parents=True)
        for nombre, texto in archivos.items():
            (base / nombre).write_text(texto, encoding="utf-8")
    return raiz


def r0(raiz: Path) -> set[str]:
    """Rutas con R0 en `violaciones`, sin importar el detalle."""
    return {p for r, p, _ in frontera.violaciones(raiz) if r == "R0"}


class TestBoundaryFamilias(unittest.TestCase):
    def test_sin_adapter_toml_no_es_puerto(self):
        raiz = arbol({"nuevo": {"hook.js": HOOK_JS}})
        self.assertFalse(frontera._familias(raiz)["nuevo"])
        self.assertIn("adapters/nuevo", r0(raiz))

    def test_con_adapter_toml_y_sin_harness_es_puerto(self):
        raiz = arbol(
            {"nuevo": {"hook.js": HOOK_JS, "adapter.toml": ADAPTER_TOML}}
        )
        self.assertTrue(frontera._familias(raiz)["nuevo"])
        self.assertNotIn("adapters/nuevo", r0(raiz))


if __name__ == "__main__":
    unittest.main()
