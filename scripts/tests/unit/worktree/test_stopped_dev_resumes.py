"""DEV-DETENIDO-DESPIERTA: the board resolves the open dependency a stopped dev waits for.

The resume decision itself moved to the Rust motor (RUST-65):
`relay-engine/tests/motor_reglas.rs` covers the wait, the single notice and the resume.
"""
from __future__ import annotations

import ast
import tempfile
import unittest
from pathlib import Path

import board.launchable as lanzables
from integracion import integracion  # RUST-52: dependencies come from the binary
from worktree_fixture import lento

TICKET = "T-1"
DEP = "T-0"
PM = "PM-test"


@integracion
@lento('subprocess: launchable planning runs in the relay binary (RUST-52)')
class StoppedDevResumesTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = str(Path(temporal.name) / "gestion")
        (Path(self.gestion) / "inbox" / ".lanzar").mkdir(parents=True)
        # Board: T-1 depends on T-0, which is still open.
        filas = [[f"{TICKET} title", "pm/test", "depende: T-0", "open", PM, "-", "2026-12-01"],
                 [f"{DEP} title", "pm/test", "—", "open", PM, "-", "2026-12-01"]]
        epica = Path(self.gestion) / "epic-x"
        epica.mkdir(parents=True)
        cabecera = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n")
        cuerpo = "".join("| " + " | ".join(c) + " |\n" for c in filas)
        (epica / "STATUS.md").write_text("# STATUS x\n\n" + cabecera + cuerpo, encoding="utf-8")

    def test_board_resolves_the_open_dependency(self):
        self.assertEqual(lanzables.dependencias_abiertas(self.gestion, TICKET), [DEP])

    def test_dependencias_abiertas_uses_only_public_ports(self):
        """M-2354: the function opens no private names from foreign modules."""
        arbol = ast.parse(Path(lanzables.__file__).read_text(encoding="utf-8"))
        fn = next(n for n in arbol.body
                  if isinstance(n, ast.FunctionDef) and n.name == "dependencias_abiertas")
        privados = [(n.module, a.name) for n in ast.walk(fn)
                    if isinstance(n, ast.ImportFrom) and n.module in ("inbox", "archivar")
                    for a in n.names if a.name.startswith("_")]
        self.assertEqual(privados, [], "M-2354: no foreign privates here")


if __name__ == "__main__":
    unittest.main()
