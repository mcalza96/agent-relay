"""RETURNED-NO-PEGA: una marca `returned` vale hasta evidencia posterior.

Si el ticket tiene un pedido lanzado después de la marca o una entrega en
`origin/main`, `estado_derivado` ignora la marca y deriva. `deferred`/`dropped`
siguen finales. Sin fecha comparable, la entrega en main gana igual.

Dobles de git y de recibos: sin red y sin recorrer `tests/` ni `scripts/`.
`@integracion` (RUST-64): `estado_derivado` alcanza `trailer.ticket_de_pedido`
sin doble unitario (D-329), asi que los casos con recibos corren contra el
binario relay de verdad.
"""
import json
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = os.path.dirname(os.path.abspath(__file__))
import messaging.mailbox as inbox  # noqa: E402
import board.status as status  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


def fila(ticket, estado):
    return f"| {ticket} título | pm/a | — | {estado} | PM-a | - | 2026-11-26 |"


@lento('ticket_de_pedido sale del binario relay de verdad')
@integracion  # RUST-64: `estado_derivado` alcanza `trailer.ticket_de_pedido` sin doble unitario (D-329)
class ReturnedNoPegaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"))
        with open(os.path.join(self.root, "PM-a.md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-a"))
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.gestion})
        env.start()
        self.addCleanup(env.stop)
        # Doble de git: sin red y sin subprocess real.
        self.proj = os.path.join(self.tmp.name, "proj")
        os.makedirs(os.path.join(self.proj, ".git"))  # marcador para en_main
        self.en_main, self.contador, self.n_pedidos = set(), 0, 0
        git = patch.object(status.subprocess, "run", side_effect=self._git)
        git.start()
        self.addCleanup(git.stop)

    def _git(self, args, **kw):
        self.assertNotIn("fetch", args)  # nunca fetch: sin red (merge-tree de RECIBO-CERRADO-DERIVA falla aquí)
        return type("R", (), {"returncode": 0 if args[-2] in self.en_main else 1})()

    def commit(self):
        self.contador += 1
        sha = f"{self.contador:040x}"
        return sha

    def push(self, sha):
        self.en_main.add(sha)

    def tablero(self, *filas):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write(CABECERA + "\n".join(filas) + "\n")

    def pedido(self, ticket, ts, *, sha=None, pr=False):
        """Pedido con su recibo (si lleva sha); `ts` es la fecha del pedido."""
        self.n_pedidos += 1
        pid = f"{ticket}--PM-a--{ts[:10].replace('-', '')}-{self.n_pedidos}"
        lanzamiento = {"id": pid, "ticket": ticket, "pm": "PM-a", "from": "PM-a",
                       "ts": ts, "project": self.proj}
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(lanzamiento) + "\n")
        if sha is not None:
            recibo = {"id": pid, "ticket": ticket, "project": self.proj,
                      "commit": sha, "status": "delivered", "gestion": self.gestion}
            if pr:
                recibo["pr"] = 42
            with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                      "w", encoding="utf-8") as f:
                json.dump(recibo, f)
        return pid

    def test_returned_con_entrega_en_main_deriva_closed(self):
        sha = self.commit()
        self.push(sha)
        self.tablero(fila("T-1", "returned 2026-11-26"))
        self.pedido("T-1", "2026-11-25T09:00:00-03:00", sha=sha)
        self.assertEqual(status.estado_derivado("T-1", self.gestion), "closed")

    def test_returned_sin_evidencia_posterior_sigue_en_returned(self):
        sha = self.commit()  # entregada, pero no en main
        self.tablero(fila("T-2", "returned 2026-11-26"))
        self.pedido("T-2", "2026-11-25T09:00:00-03:00", sha=sha, pr=True)
        self.assertEqual(status.estado_derivado("T-2", self.gestion), "returned")

    def test_pedido_lanzado_despues_de_la_marca_ignora_returned(self):
        sha = self.commit()  # sin main: la evidencia es el pedido posterior
        self.tablero(fila("T-3", "returned 2026-11-25"))
        self.pedido("T-3", "2026-11-26T10:00:00-03:00", sha=sha)
        self.assertEqual(status.estado_derivado("T-3", self.gestion), "in progress")

    def test_pedido_anterior_a_la_marca_no_vence_returned(self):
        sha = self.commit()
        self.tablero(fila("T-4", "returned 2026-11-26"))
        self.pedido("T-4", "2026-11-25T09:00:00-03:00", sha=sha, pr=True)
        self.assertEqual(status.estado_derivado("T-4", self.gestion), "returned")

    def test_sin_fecha_comparable_la_entrega_en_main_gana_igual(self):
        sha = self.commit()
        self.push(sha)
        self.tablero(fila("T-5", "returned (espera dueño)"))
        self.pedido("T-5", "2026-11-25T09:00:00-03:00", sha=sha)
        self.assertEqual(status.estado_derivado("T-5", self.gestion), "closed")

    def test_sin_fecha_comparable_y_sin_main_sigue_en_returned(self):
        sha = self.commit()
        self.tablero(fila("T-6", "returned (espera dueño)"))
        self.pedido("T-6", "2026-11-27T09:00:00-03:00", sha=sha)
        self.assertEqual(status.estado_derivado("T-6", self.gestion), "returned")

    def test_returned_sin_pedidos_ni_recibos_sigue_en_returned(self):
        self.tablero(fila("T-7", "returned 2026-11-26"))
        self.assertEqual(status.estado_derivado("T-7", self.gestion), "returned")

    def test_deferred_y_dropped_no_cambian_con_entrega_en_main(self):
        sha = self.commit()
        self.push(sha)
        self.tablero(fila("T-8", "deferred (espera dueño)"),
                     fila("T-9", "dropped 2026-11-25 (lo cubre OTRO)"))
        self.pedido("T-8", "2026-11-25T09:00:00-03:00", sha=sha)
        self.pedido("T-9", "2026-11-25T09:00:00-03:00", sha=sha)
        self.assertEqual(status.estado_derivado("T-8", self.gestion), "deferred")
        self.assertEqual(status.estado_derivado("T-9", self.gestion), "dropped")


if __name__ == "__main__":
    unittest.main()
