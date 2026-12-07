"""Candados CIERRE-LINEA-POSTMERGE: un test por punto de la Solución.

Las comprobaciones de la línea las prueba crates/relay-request/tests/lineas_cierre.rs
(RUST-66 3c); aquí queda la propagación del fallo al CLI.
"""
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from cli import dev_worktree as cli_dev


class CierreLineaPostmergeTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.proyecto = str(self.root / "proj")
        (self.root / ".lineas").mkdir()
        self.estado = self.root / ".lineas" / "linea.json"
        self.directorio = self.root / "wt-inexistente"
        self._escribir_estado()

    def _escribir_estado(self):
        self.estado.write_text(json.dumps({
            "linea": "linea", "project": self.proyecto,
            "branch": "pm/linea", "directory": str(self.directorio),
        }))

    def test_fallo_del_cierre_de_linea_llega_al_cli(self):
        """`cerrar --linea` no termina en éxito si el cierre de la línea falla."""
        with patch.object(cli_dev._gestion, "buzon", return_value=None), patch.object(
                cli_dev._lineas, "close_line",
                side_effect=ValueError("la línea avanzó durante el cierre")):
            with self.assertRaises(SystemExit) as salida:
                cli_dev.main(["cerrar", str(self.root), "--linea", "linea",
                              "--integrado", "1" * 40])
        self.assertNotEqual(salida.exception.code, 0)


if __name__ == "__main__":
    unittest.main()
