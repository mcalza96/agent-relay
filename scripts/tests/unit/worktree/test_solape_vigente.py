"""COLA-REUBICA-SIN-SOLAPE: dos PRs al día sobre el mismo archivo se registran.

Rojo sin el fix: `register_pr` del segundo rechazaba «solapa archivos con el PR»
y frenaba una PR verde. La fila de merge prueba la fusión con main y devuelve
sola el conflicto de texto o el rojo; el rechazo por conflicto aquí se mantiene.
Dobles de git y gh: sin subprocess ni git directo (T1/T3).
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path


import messaging.mailbox as inbox  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from worktree import register as dw_registro  # noqa: E402

BASE, MAIN, HEAD = "a" * 40, "b" * 40, "c" * 40
PID_UNO, PID_DOS = "T-SOL--PM-test--001", "T-SOL--PM-test--002"
ARCHIVO = "scripts/comun.py"


class SolapeVigenteTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.gestion = base / "gestion"
        self.project = base / "app"
        self.project.mkdir()
        self.entry_dos = self._entry(PID_DOS)
        self._recibo(PID_UNO, self._entry(PID_UNO), pr=1, pr_head=HEAD)
        self._recibo(PID_DOS, self.entry_dos)

    def _entry(self, pid):
        return {"id": pid, "project": str(self.project), "branch": f"dev/{pid}",
                "base": BASE, "gestion": str(self.gestion),
                "directory": str(Path(self.tmp.name) / "wt"), "session": f"ses_{pid}"}

    def _recibo(self, pid, entry, **extra):
        datos = {k: entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(status="delivered", commit=HEAD, **extra)
        inbox.write_request(str(dw_nucleo.receipt(self.root, pid)), datos)



    def test_registro_ya_no_tiene_solapado(self):
        """Criterio 2: el rechazo por solape desaparece del módulo."""
        self.assertFalse(hasattr(dw_registro, "_solapado_con_otro_pr"))

if __name__ == "__main__":
    unittest.main()
