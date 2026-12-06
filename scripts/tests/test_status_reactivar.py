"""REACTIVAR-DIFERIDO: una fila `deferred` vuelve al flujo derivado.

Candados del ticket: pending con nota y cita, closed con recibo en main,
dropped final, solo desde deferred, nota obligatoria, relectura atómica y CLI
con evento. Sin procesos reales: git y commitear son dobles, igual que en
`test_estado_derivado.py`.
"""
import json
import os
import sys
import tempfile

import unittest
from unittest.mock import patch

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)
import board.auto_close as cierre_auto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.status as status  # noqa: E402
import worktree_fixture  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


def fila(ticket, estado, dep="—"):
    return f"| {ticket} título | pm/a | {dep} | {estado} | PM-a | - | 2026-11-25 |"


@lento('ticket_de_pedido sale del binario relay de verdad')
@integracion  # RUST-64: `estado_derivado` alcanza `ticket_de_pedido` sin doble unitario (D-329)
class ReactivarTest(unittest.TestCase):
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
        # dobles de git y de commit: sin red, sin subprocesos reales
        self.proj = os.path.join(self.tmp.name, "proj")
        os.makedirs(os.path.join(self.proj, ".git"))  # marcador de repo para el doble de git
        self.en_main, self.contador, self.ultimo = set(), 0, None
        self.n_recibos = 0
        git = patch.object(status.subprocess, "run", side_effect=self._git)
        git.start()
        self.addCleanup(git.stop)
        commitear = patch.object(status.gmod, "commitear", return_value=None)
        commitear.start()
        self.addCleanup(commitear.stop)

    def _git(self, args, **kw):
        self.assertNotIn("fetch", args)  # nunca fetch: sin red
        return type("R", (), {"returncode": 0 if args[-2] in self.en_main else 1})()

    def commit(self, texto):
        self.contador += 1
        self.ultimo = f"{self.contador:040x}"
        return self.ultimo

    def push(self):
        self.en_main.add(self.ultimo)

    def tablero(self, *filas):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write(CABECERA + "\n".join(filas) + "\n")

    def recibo(self, ticket, commit, *, estado="delivered"):
        self.n_recibos += 1
        pid = f"{ticket}--PM-a--20261125120000-{self.n_recibos}"
        datos = {"id": pid, "ticket": ticket, "project": self.proj,
                 "commit": commit, "status": estado, "gestion": self.gestion}
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)
        return pid

    def celda(self, ticket):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), encoding="utf-8") as f:
            for linea in f:
                celdas = cierre_auto._celdas(linea)
                if celdas and celdas[0].startswith(ticket + " "):
                    return celdas[3]
        raise AssertionError(f"sin fila de {ticket}")

    def reactivar(self, *a, **k):
        if not hasattr(status, "reactivar"):
            self.fail("sin el fix: status.reactivar no existe")
        return status.reactivar(*a, **k)

    def test_reactivar_deferred_sin_recibos_da_pending_con_nota_y_cita(self):
        self.tablero(fila("T-1", "deferred 2026-11-28 (espera GATE-SIMPLE"
                                 " [decisión-dueño] M-1097)"))
        resultado = self.reactivar(self.gestion, "T-1", "GATE-SIMPLE cerrado",
                                   hoy="2026-11-29")
        self.assertIn("T-1: deferred → pending", resultado)
        celda = self.celda("T-1")
        self.assertTrue(celda.startswith(
            "pending 2026-11-29 (reactivado: GATE-SIMPLE cerrado"), celda)
        self.assertIn("[decisión-dueño] M-1097", celda)
        self.assertEqual(status.gmod.commitear.call_count, 1)
        self.assertEqual(status.gmod.commitear.call_args[0][1], ["epic-x/STATUS.md"])
        self.assertIn("gestion: status.py reactivar T-1 pending",
                      status.gmod.commitear.call_args[0][2])

    def test_reactivar_deferred_con_recibo_en_main_da_closed(self):
        sha = self.commit("entrega T-2")
        self.push()
        self.tablero(fila("T-2", "deferred 2026-11-28 (espera GATE-SIMPLE)"))
        self.recibo("T-2", sha)
        self.reactivar(self.gestion, "T-2", "GATE-SIMPLE cerrado", hoy="2026-11-29")
        celda = self.celda("T-2")
        self.assertTrue(celda.startswith("closed 2026-11-29 (reactivado:"), celda)
        self.assertEqual(status.gmod.commitear.call_count, 1)

    def test_reactivar_dropped_rechaza_sin_escribir_ni_commitear(self):
        self.tablero(fila("T-3", "dropped 2026-11-25 (lo cubre OTRO)"))
        antes = self.celda("T-3")
        with self.assertRaisesRegex(ValueError, "dropped es final"):
            self.reactivar(self.gestion, "T-3", "por qué", hoy="2026-11-29")
        self.assertEqual(self.celda("T-3"), antes)
        self.assertEqual(status.gmod.commitear.call_count, 0)

    def test_reactivar_pending_y_returned_rechaza(self):
        for estado in ("pending", "returned 2026-11-25 (revisión devuelta)"):
            with self.subTest(estado=estado):
                self.tablero(fila("T-4", estado))
                antes = self.celda("T-4")
                with self.assertRaisesRegex(ValueError, "reactivar solo sale de deferred"):
                    self.reactivar(self.gestion, "T-4", "por qué", hoy="2026-11-29")
                self.assertEqual(self.celda("T-4"), antes)
        self.assertEqual(status.gmod.commitear.call_count, 0)

    def test_reactivar_nota_vacia_rechaza_sin_escribir(self):
        self.tablero(fila("T-5", "deferred 2026-11-28 (espera X)"))
        antes = self.celda("T-5")
        for nota in ("", "   "):
            with self.subTest(nota=nota):
                with self.assertRaisesRegex(ValueError, "reactivar exige --nota"):
                    self.reactivar(self.gestion, "T-5", nota, hoy="2026-11-29")
        self.assertEqual(self.celda("T-5"), antes)
        self.assertEqual(status.gmod.commitear.call_count, 0)

    def test_reactivar_relectura_atomica_rechaza_cambio(self):
        self.tablero(fila("T-6", "deferred 2026-11-28 (espera X)"))
        cambio = patch.object(status, "_escribir_celda", return_value="cambio")
        cambio.start()
        self.addCleanup(cambio.stop)
        with self.assertRaisesRegex(ValueError, "otro proceso movió .* reintenta"):
            self.reactivar(self.gestion, "T-6", "por qué", hoy="2026-11-29")
        self.assertEqual(status.gmod.commitear.call_count, 0)

    def test_cli_reactivar_devuelve_cero_y_suelta_evento(self):
        import core.projects as proyectos  # el mismo módulo que importa `status.main`
        self.tablero(fila("T-7", "deferred 2026-11-28 (espera X)"))
        suelto = patch.object(proyectos, "suelto")
        suelto.start()
        self.addCleanup(suelto.stop)
        try:
            self.assertEqual(status.main(["reactivar", self.gestion, "T-7", "--nota", "x"]), 0)
        except SystemExit:
            self.fail("sin el fix: status.main reactivar terminó con SystemExit")
        self.assertEqual(proyectos.suelto.call_count, 1)
        self.assertEqual(proyectos.suelto.call_args[0], ("lanzar", self.root))
        self.assertTrue(self.celda("T-7").startswith("pending "))
        with self.assertRaises(SystemExit) as ctx:
            status.main(["reactivar", self.gestion, "T-7"])
        self.assertEqual(ctx.exception.code, 2)


if __name__ == "__main__":
    unittest.main()
