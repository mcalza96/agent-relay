"""El `gate_reglas` que declara el proyecto lo acepta el adapter tal cual.

2026-12-01: `gate_reglas` declaraba `--workers auto` y `python_unittest reglas`
no lo conocía; desde REGLAS-EN-ENTREGAR cada `entregar` de agent-relay
terminó en «unrecognized arguments: --workers auto» y ninguna entrega llegó
al gate (12:17 → 13:1x).
"""
from __future__ import annotations

import contextlib
import importlib.util
import io
import shlex
import tomllib
import unittest
from pathlib import Path
from unittest import mock

RAIZ = Path(__file__).resolve().parents[4]
ADAPTER = RAIZ / "adapters" / "gate" / "python_unittest.py"


def _adapter():
    spec = importlib.util.spec_from_file_location("python_unittest_adapter", ADAPTER)
    modulo = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(modulo)
    return modulo


class DeclaredRulesCommandTest(unittest.TestCase):
    def test_gate_reglas_del_proyecto_parsea_en_el_adapter(self):
        config = tomllib.loads((RAIZ / ".agent-relay" / "proyecto.toml").read_text())
        orden = config.get("gate_reglas") or config.get("project", {}).get("gate_reglas")
        self.assertTrue(orden, "proyecto.toml no declara gate_reglas")
        partes = shlex.split(orden)
        self.assertIn("reglas", partes)
        argumentos = partes[partes.index("reglas") + 1:]
        adapter = _adapter()
        with mock.patch.object(adapter, "_gate_siempre", return_value=[]), \
                contextlib.redirect_stdout(io.StringIO()), \
                contextlib.redirect_stderr(io.StringIO()) as errores:
            try:
                codigo = adapter._reglas(argumentos)
            except SystemExit as salida:  # argparse rechaza los argumentos
                self.fail(f"reglas rechaza {argumentos}: {errores.getvalue().strip()}"
                          f" (código {salida.code})")
        self.assertEqual(codigo, 0)


if __name__ == "__main__":
    unittest.main()
