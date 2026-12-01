"""EJEC-LF · LANZAR-FILA: ningún dev sin fila en STATUS.

Candado rojo sin el cambio (prepare no miraba STATUS): los tres casos de rechazo
lanzan worktree en vez de rechazar. Con el cambio, los cinco pasan.
"""
import re
import sys
import unittest
from integracion import salta_en_rapido
from pathlib import Path

from worktree import delivery as dw_entrega; from worktree import state as dw_nucleo
from dw_fixture import DevWorktreeFixture
from worktree_fixture import lento  # noqa: E402


@salta_en_rapido
@lento('worktree real del fixture con STATUS.md y ramas de lanzamiento')
class EjecLfTest(DevWorktreeFixture, unittest.TestCase):
    MENSAJE = "agrega la fila de {} en epic-*/STATUS.md antes de lanzar"

    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)

    def fila(self, epic, ticket, estado):
        d = self.root.parent / epic
        d.mkdir(parents=True, exist_ok=True)
        p = d / "STATUS.md"
        if not p.is_file():
            p.write_text("# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                         "|---|---|---|---|---|---|---|\n")
        with p.open("a") as f:
            f.write(f"| {ticket} | pm/ejecutable | — | {estado} | dev | rep | 2026-11-19 |\n")

    def preparar(self, ticket, retry=False):
        entry = {"id": f"{ticket}--PM-test--001", "project": str(self.project),
                 "ticket": ticket, "pm": "PM-test", "session": "ses_" + ticket}
        if retry:
            entry["retry"] = True
        return dw_entrega.prepare(str(self.root), entry)

    def rama(self, ticket):
        return f"dev/{ticket}--PM-test--001"

    def test_sin_fila_rechaza_antes_de_crear(self):
        self.fila("epic-x", "LF-OTRO", "pending")
        with self.assertRaisesRegex(ValueError, re.escape(self.MENSAJE.format("LF-SIN"))):
            self.preparar("LF-SIN")
        self.assertNotIn(self.rama("LF-SIN"), self.git_fixture("branch", "--list"))

    def test_dos_filas_rechaza(self):
        self.fila("epic-a", "LF-DUP", "pending")
        self.fila("epic-b", "LF-DUP", "pending")
        with self.assertRaisesRegex(ValueError, re.escape("LF-DUP tiene 2 filas en epic-*/STATUS.md; lanzar exige una sola")):
            self.preparar("LF-DUP")
        self.assertNotIn(self.rama("LF-DUP"), self.git_fixture("branch", "--list"))

    def test_fila_closed_rechaza(self):
        self.fila("epic-x", "LF-CER", "closed 2026-11-19 (merge abc)")
        with self.assertRaisesRegex(ValueError, re.escape("la fila de LF-CER está en «closed»; no es lanzable")):
            self.preparar("LF-CER")
        self.assertNotIn(self.rama("LF-CER"), self.git_fixture("branch", "--list"))

    def test_fila_pending_lanza(self):
        self.fila("epic-x", "LF-PEN", "pending")
        data = self.preparar("LF-PEN")
        self.assertTrue(Path(data["directory"]).exists())
        self.assertEqual(dw_nucleo.metadata(data["directory"])["id"], "LF-PEN--PM-test--001")

    def test_reintento_sobre_closed_lanza(self):
        # PASO 0 (PM): ~10 reintentos legítimos iban sobre returned/reported/closed;
        # --retry salta el estado pero no la fila única.
        self.fila("epic-x", "LF-RE", "closed 2026-11-19 (merge abc)")
        data = self.preparar("LF-RE", retry=True)
        self.assertTrue(Path(data["directory"]).exists())


if __name__ == "__main__":
    unittest.main()
