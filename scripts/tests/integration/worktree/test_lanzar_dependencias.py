"""LANZAR-DEPENDENCIAS: no lanzar con un predecesor abierto sin excepción citada.

Candados: (1) predecesor abierto → rechazo que lo nombra y sin worktree;
(2) excepción citada en la fila → se admite; (3) al cerrar el predecesor, el
mismo pedido se admite sin cambios. R2: las referencias M-NNN/D-NN se ignoran
y un token sin fila en STATUS rechaza con «dependencia inexistente X». La
lectura de dependencias es la de inbox.
"""
import re
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import delivery as dw_entrega; from worktree import state as dw_nucleo  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402
from dw_fixture import DevWorktreeFixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402


@salta_en_rapido
@lento('worktree real del fixture con dependencias y ramas')
class LanzarDependenciasTest(DevWorktreeFixture, unittest.TestCase):
    def git_fixture(self, *args, **kwargs):
        """T1: git lo ejecuta el fixture; el test solo pide el resultado."""
        return self.git(*args, **kwargs)

    def fila(self, ticket, depende, estado):
        d = self.root.parent / "epic-x"
        d.mkdir(parents=True, exist_ok=True)
        p = d / "STATUS.md"
        if not p.is_file():
            p.write_text("# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                         "|---|---|---|---|---|---|---|\n")
        with p.open("a") as f:
            f.write(f"| {ticket} | pm/ejecutable | {depende} | {estado} | dev | rep | 2026-11-23 |\n")
        return p

    def entry(self, ticket="DEP-HIJO"):
        return {"id": f"{ticket}--PM-test--001", "project": str(self.project),
                "ticket": ticket, "pm": "PM-test", "session": "ses_" + ticket}

    def directorio(self, ticket="DEP-HIJO"):
        return Path(dw_nucleo._location(str(self.project), self.entry(ticket)["id"])[0])

    def rama(self, ticket="DEP-HIJO"):
        return f"dev/{ticket}--PM-test--001"

    def test_1_predecesor_abierto_rechaza_y_no_crea_worktree(self):
        self.fila("DEP-PRED", "—", "in progress 2026-11-23")
        self.fila("DEP-HIJO", "depende: DEP-PRED", "pending 2026-11-23")
        with self.assertRaisesRegex(
                ValueError,
                re.escape("DEP-HIJO no se lanza: predecesor abierto DEP-PRED")):
            dw_entrega.prepare(str(self.root), self.entry())
        self.assertNotIn(self.rama(), self.git_fixture("branch", "--list"))
        self.assertFalse(self.directorio().exists())

    def test_2_excepcion_decision_dueño_admite(self):
        self.fila("DEP-PRED2", "—", "in progress 2026-11-23")
        self.fila("DEP-HIJO2", "depende: DEP-PRED2 [decisión-dueño] M-999 autoriza",
                  "pending 2026-11-23")
        data = dw_entrega.prepare(str(self.root), self.entry("DEP-HIJO2"))
        self.assertTrue(Path(data["directory"]).is_dir())
        self.assertIn(self.rama("DEP-HIJO2"), self.git_fixture("branch", "--list"))

    def test_2b_excepcion_decisiones_admite(self):
        self.fila("DEP-PRED3", "—", "in progress 2026-11-23")
        self.fila("DEP-HIJO3",
                  "depende: DEP-PRED3 decisiones/pm-ocioso-2026-11-20.md autoriza",
                  "pending 2026-11-23")
        data = dw_entrega.prepare(str(self.root), self.entry("DEP-HIJO3"))
        self.assertTrue(Path(data["directory"]).is_dir())

    def test_3_cerrar_predecesor_admite_mismo_pedido(self):
        abierta = "| DEP-PRED4 | pm/ejecutable | — | in progress 2026-11-23 | dev | rep | 2026-11-23 |"
        cerrada = "| DEP-PRED4 | pm/ejecutable | — | closed 2026-11-23 (merge abc) | dev | rep | 2026-11-23 |"
        p = self.fila("DEP-PRED4", "—", "in progress 2026-11-23")
        self.fila("DEP-HIJO4", "depende: DEP-PRED4", "pending 2026-11-23")
        pedido = self.entry("DEP-HIJO4")
        with self.assertRaisesRegex(ValueError, re.escape("predecesor abierto DEP-PRED4")):
            dw_entrega.prepare(str(self.root), dict(pedido))
        self.assertNotIn(self.rama("DEP-HIJO4"), self.git_fixture("branch", "--list"))

        texto = p.read_text()
        self.assertIn(abierta, texto)
        p.write_text(texto.replace(abierta, cerrada))
        data = dw_entrega.prepare(str(self.root), dict(pedido))  # pedido sin cambios
        self.assertTrue(Path(data["directory"]).is_dir())

    def test_referencias_M_y_D_no_bloquean_si_FOO_esta_closed(self):
        # Rojo sin el fix: el token M-3002 se toma como predecesor abierto.
        self.fila("FOO", "—", "closed 2026-11-23 (merge abc)")
        self.fila("DEP-HIJO6", "depende: M-3002, D-24, FOO", "pending 2026-11-23")
        data = dw_entrega.prepare(str(self.root), self.entry("DEP-HIJO6"))
        self.assertTrue(Path(data["directory"]).is_dir())
        self.assertIn(self.rama("DEP-HIJO6"), self.git_fixture("branch", "--list"))

    def test_dependencia_inexistente_rechaza_nombrandola(self):
        # Rojo sin el fix: se rechaza como «predecesor abierto BAR».
        self.fila("DEP-HIJO7", "depende: BAR", "pending 2026-11-23")
        with self.assertRaisesRegex(
                ValueError, re.escape("dependencia inexistente BAR: corrige la fila")):
            dw_entrega.prepare(str(self.root), self.entry("DEP-HIJO7"))
        self.assertNotIn(self.rama("DEP-HIJO7"), self.git_fixture("branch", "--list"))
        self.assertFalse(self.directorio("DEP-HIJO7").exists())

    def test_reutiliza_lectura_de_inbox_sin_segundo_parseo(self):
        self.fila("DEP-INYECTADO", "—", "pending 2026-11-23")
        self.fila("DEP-HIJO5", "sin dependencias declaradas", "in progress 2026-11-23")
        with patch.object(inbox, "_deps_fila", return_value=["DEP-INYECTADO"]):
            with self.assertRaisesRegex(ValueError, re.escape("predecesor abierto DEP-INYECTADO")):
                dw_entrega.prepare(str(self.root), self.entry("DEP-HIJO5"))


if __name__ == "__main__":
    unittest.main()
