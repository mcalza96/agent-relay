"""EVENTOS-ESPERA-A: el fallo transitorio es una señal tipada y fail-closed.

Las pasadas del motor que re-evalúan la espera viven en Rust (RUST-65):
`relay-engine/tests/motor_reglas.rs`. Sin subprocess, git directo ni time.sleep.
"""
from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from worktree import state as nucleo; from worktree import register as registro  # noqa: E402

SCRIPTS = Path(__file__).resolve().parents[1]
ERROR_504 = "HTTP 504: 504 Gateway Timeout (https://api.github.com/graphql)"


class ClasificadorTest(unittest.TestCase):
    """Criterio 1 y 7: señal tipada, fail-closed y sin solape reintroducido."""

    def test_1_clasificador_fail_closed(self):
        transitorio = nucleo.fallo("gh repo view", ERROR_504)
        self.assertIsInstance(transitorio, nucleo.Espera)
        self.assertIsInstance(transitorio, ValueError)
        self.assertEqual(transitorio.tipo, "transitorio")
        self.assertEqual(str(transitorio), f"gh repo view: {ERROR_504}")

        for comando, motivo in (("gh x", "gh: red caída"),
                                ("git push", "! [rejected] dev/x -> dev/x (non-fast-forward)")):
            definitivo = nucleo.fallo(comando, motivo)
            self.assertIsInstance(definitivo, ValueError)
            self.assertNotIsInstance(definitivo, nucleo.Espera)
            self.assertEqual(str(definitivo), f"{comando}: {motivo}")

    def test_7_sin_espera_merge_por_solape(self):
        self.assertFalse(hasattr(registro, "_solapado_con_otro_pr"))
        self.assertNotIn("Espera", (SCRIPTS / "worktree/register.py").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
