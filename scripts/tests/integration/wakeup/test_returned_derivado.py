"""RETURNED-DERIVADO: `returned` sale de la revisión `devuelve` del recibo.

Cuatro candados: revisión devuelta vigente → returned; pedido de corrección
vivo posterior → in progress; revisión `ok` (o sobre otro commit) no cambia
nada frente a hoy; y el punto único AST sigue pasando sin editarlo.

Dobles de git y de vida de pedido: sin red y sin recorrer `scripts/`.
`@integracion` (RUST-64): `status.recibos` alcanza `trailer.ticket_de_pedido`
vía `auto_close`, sin doble unitario (D-329); el binario `relay` decide.
"""
import json
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import board.auto_close as cierre_auto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.status as status  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
HOY = "2026-11-28"


def fila(ticket, estado):
    return f"| {ticket} título | pm/a | — | {estado} | PM-a | - | {HOY} |"


@lento('ticket_de_pedido sale del binario relay de verdad')
@integracion  # RUST-64: `status.recibos` alcanza `trailer.ticket_de_pedido` sin doble unitario (D-329)
class ReturnedDerivadoTest(unittest.TestCase):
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
        self.proj = os.path.join(self.tmp.name, "proj")
        os.makedirs(os.path.join(self.proj, ".git"))  # marcador de repo para el doble de git
        self.en_main, self.contador, self.n_pedidos = set(), 0, 0
        git = patch.object(status.subprocess, "run", side_effect=self._git)
        git.start()
        self.addCleanup(git.stop)
        commitear = patch.object(status.gmod, "commitear", return_value=None)
        commitear.start()
        self.addCleanup(commitear.stop)

    def _git(self, args, **kw):
        self.assertNotIn("fetch", args)
        return type("R", (), {"returncode": 0 if args[-2] in self.en_main else 1})()

    def commit(self):
        self.contador += 1
        return f"{self.contador:040x}"

    def tablero(self, *filas):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write(CABECERA + "\n".join(filas) + "\n")

    def celda(self, ticket):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), encoding="utf-8") as f:
            for linea in f:
                celdas = cierre_auto._celdas(linea)
                if celdas and celdas[0].startswith(ticket + " "):
                    return celdas[3]
        raise AssertionError(f"sin fila de {ticket}")

    def pedido(self, ticket, ts, *, sha=None, revision=None, pr=False,
               revision_commit=None):
        """Lanzamiento con recibo opcional; `revision` es la que escribe `dw.revisar`."""
        self.n_pedidos += 1
        pid = f"{ticket}--PM-a--{ts[:10].replace('-', '')}-{self.n_pedidos}"
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": pid, "ticket": ticket, "pm": "PM-a",
                                "ts": ts, "project": self.proj}) + "\n")
        if sha is not None:
            datos = {"id": pid, "ticket": ticket, "project": self.proj,
                     "commit": sha, "status": "delivered", "gestion": self.gestion}
            if pr:
                datos["pr"] = 42
            if revision is not None:
                datos["revision"] = {"veredicto": revision,
                                     "commit": revision_commit or sha,
                                     "por": "PM-a", "motivo": "falta el informe",
                                     "fecha": ts}
            with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                      "w", encoding="utf-8") as f:
                json.dump(datos, f)
        return pid

    def test_1_revision_devuelve_vigente_da_returned_sin_escribir_la_celda(self):
        sha = self.commit()
        self.tablero(fila("R-1", "in progress " + HOY))
        self.pedido("R-1", "2026-11-27T12:00:00-03:00", sha=sha, revision="devuelve")
        antes = self.celda("R-1")
        self.assertEqual(status.estado_derivado("R-1", self.gestion), "returned")
        self.assertEqual(self.celda("R-1"), antes)

    def test_2_pedido_de_correccion_vivo_posterior_da_in_progress(self):
        sha = self.commit()
        self.tablero(fila("R-2", "in progress " + HOY))
        self.pedido("R-2", "2026-11-27T12:00:00-03:00", sha=sha, revision="devuelve")
        self.pedido("R-2", "2026-11-28T12:00:00-03:00")  # corrección: sin recibo aún
        con_vida = patch.object(wake_nucleo, "estado_pedido", return_value="vivo")
        con_voto = patch.object(wake_nucleo, "vivo_para", return_value=True)
        with con_vida, con_voto:
            self.assertEqual(status.estado_derivado("R-2", self.gestion), "in progress")

    def test_3_revision_ok_no_cambia_frente_a_hoy(self):
        sha = self.commit()
        self.tablero(fila("R-3", "in progress " + HOY))
        self.pedido("R-3", "2026-11-27T12:00:00-03:00", sha=sha, revision="ok")
        self.assertEqual(status.estado_derivado("R-3", self.gestion), "in progress")

    def test_revision_devuelve_sobre_otro_commit_no_da_returned(self):
        sha = self.commit()
        self.tablero(fila("R-4", "in progress " + HOY))
        self.pedido("R-4", "2026-11-27T12:00:00-03:00", sha=sha, revision="devuelve",
                    revision_commit="0" * 40)
        self.assertEqual(status.estado_derivado("R-4", self.gestion), "in progress")

    def test_entrega_en_main_gana_a_la_revision_devuelta(self):
        sha = self.commit()
        self.en_main.add(sha)
        self.tablero(fila("R-5", "in progress " + HOY))
        self.pedido("R-5", "2026-11-27T12:00:00-03:00", sha=sha, revision="devuelve")
        self.assertEqual(status.estado_derivado("R-5", self.gestion), "closed")

    def test_solo_sincronizar_escribe_el_derivado(self):
        sha = self.commit()
        self.tablero(fila("R-6", "in progress " + HOY))
        self.pedido("R-6", "2026-11-27T12:00:00-03:00", sha=sha, revision="devuelve")
        self.assertIn("returned", status.MOTIVOS,
                      "sin el fix status.py no declara MOTIVOS['returned']")
        esperado = f"epic-x/R-6: in progress → returned: {status.MOTIVOS['returned']}"
        self.assertEqual(status.migrar(self.gestion), [esperado])
        self.assertEqual(status.sincronizar(self.gestion, hoy=HOY), [esperado])
        self.assertTrue(self.celda("R-6").startswith("returned (auto: "))


if __name__ == "__main__":
    unittest.main()
