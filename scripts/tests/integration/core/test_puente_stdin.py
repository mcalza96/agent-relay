"""PUENTE-STDIN: a bridge payload over the argv limit reaches the real binary by stdin.

On 2026-12-04 `entregar` died with E2BIG: `evidencia.current_green` passed the
gate ledger (4216 rows, 13.7 MB) as one argv string. Red without the fix.
"""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

from core import rust_puente  # noqa: E402


@integracion
class PuenteStdinTest(unittest.TestCase):
    @lento('runs the real relay binary with a 16 MB payload')
    def test_payload_mayor_que_argv_llega_por_stdin(self):
        if rust_puente._binario() is None:
            self.skipTest("sin binario relay")
        fila = {"sha": "a" * 40, "arbol": "b" * 40, "resultado": "rojo", "relleno": "x" * 4000}
        filas = [dict(fila, n=i) for i in range(4000)]  # ~16 MB, over the macOS argv limit
        salida = rust_puente.llamar("gate_cola", {"op": "evidencia.current_green", "filas": filas,
                                                  "verdes": [False] * len(filas), "arbol": "c" * 40,
                                                  "nivel": "seleccion"})
        self.assertIsNone(salida["fila"])


if __name__ == "__main__":
    unittest.main()
