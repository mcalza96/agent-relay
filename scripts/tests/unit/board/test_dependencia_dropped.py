"""DEPENDENCIA-DROPPED: una fila `dropped` no deja abierta la dependencia de otro.

Rojo sin el fix: `cerrados` solo admitía filas `closed`, así que una fila A con
`depende: B` y B `dropped` salía «dependencia abierta: B» para siempre.
`returned` y `deferred` siguen bloqueando: no son terminales.
"""
import json
import os
import sys
import tempfile
from integracion import integracion  # noqa: E402  # RUST-52: launchable planning runs in the binary
import worktree_fixture  # noqa: E402  # RUST-52
import unittest

import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402

CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n" \
           "|---|---|---|---|---|---|---|\n"


@integracion
@worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
class DependenciaDroppedTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-D", "tickets"))
        self.status = os.path.join(self.gestion, "epic-D", "STATUS.md")
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)

    def fila(self, ticket, dep="-", state="pending"):
        return f"| {ticket} algo | pm/a | {dep} | {state} | - | - | 2026-11-23 |\n"

    def filas(self, *filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("# STATUS D\n\n" + CABECERA + "".join(filas))

    def ticket(self, ticket):
        with open(os.path.join(self.gestion, "epic-D", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(f"# {ticket}\n\n## Files\n\n- `scripts/{ticket.lower()}.py`\n")

    def motivos(self):
        return {r["ticket"]: r["motivo"] for r in inbox.lanzables(self.gestion)}

    def test_b_dropped_deja_a_lanzable_sin_dependencia_abierta(self):
        self.filas(self.fila("D-A", "depende: D-B"),
                   self.fila("D-B", state="dropped 2026-11-23 (lo cubre OTRO)"))
        self.ticket("D-A")
        self.ticket("D-B")
        motivos = self.motivos()
        self.assertIsNone(motivos["D-A"], motivos["D-A"])

    def test_returned_y_deferred_siguen_bloqueando(self):
        for estado in ("returned", "deferred"):
            with self.subTest(estado=estado):
                self.filas(self.fila("D-A", "depende: D-B"),
                           self.fila("D-B", state=f"{estado} 2026-11-23 (vuelve)"))
                self.ticket("D-A")
                self.ticket("D-B")
                self.assertEqual(self.motivos()["D-A"], "dependencia abierta: D-B")

    def test_cerrados_de_avisos_no_incluye_dropped_ni_returned_ni_deferred(self):
        filas = [
            ("epic-D", "D-A", ["D-A", "pm/a", "depende: D-B", "pending",
                               "-", "-", "x"]),
            ("epic-D", "D-B", ["D-B", "pm/a", "-",
                               "dropped 2026-11-23 (lo cubre OTRO)", "-", "-", "x"]),
            ("epic-D", "D-C", ["D-C", "pm/a", "-",
                               "returned 2026-11-23 (vuelve)", "-", "-", "x"]),
            ("epic-D", "D-D", ["D-D", "pm/a", "-",
                               "deferred 2026-11-23 (espera)", "-", "-", "x"]),
        ]
        # `cerrados` es compartido con los avisos: dropped sigue generando
        # «traba: ... espera a D-B» para limpiar la dependencia (STATUS-DEPENDE).
        _, cerrados = lanzables.lanzables_y_oportunidades_datos(filas)
        self.assertNotIn("D-B", cerrados)
        self.assertNotIn("D-C", cerrados)
        self.assertNotIn("D-D", cerrados)


if __name__ == "__main__":
    unittest.main()
