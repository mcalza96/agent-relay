"""Candados CUPO-DEMANDA-REAL: el cupo que otro no usa se presta.

- A con 6 devs y un ticket lanzable; B con 1 dev y tres pending bloqueadas por
  dependencias: con tope 12, `puede_lanzar(A)` True (rojo sin el fix).
- Si B tiene un ticket lanzable salvo por el cupo, A no lanza (como hoy).
- Con la máquina en el tope, nadie lanza.

Sin procesos ni sesión: `estado_pedido` se inyecta y la demanda se lee de los
STATUS reales de dos gestiones temporales.
"""
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")

import wakeup.wake_loop as wake_nucleo  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class CupoDemandaRealTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestiones = {}
        self.estados = {}
        for nombre in ("a", "b"):
            gestion = os.path.join(self.tmp.name, nombre + "-gestion")
            os.makedirs(os.path.join(gestion, "inbox", ".lanzar"))
            os.makedirs(os.path.join(gestion, "epic-Q", "tickets"))
            self.filas(nombre, [])
            with open(os.path.join(gestion, "inbox", ".pm-sessions.json"), "w",
                      encoding="utf-8") as f:
                json.dump({"PM-q": {"id": "ses-q", "harness": "opencode"}}, f)
            self.gestiones[nombre] = gestion
        parche = mock.patch.object(wake_nucleo, "estado_pedido",
                                   side_effect=self._estado)
        parche.start()
        self.addCleanup(parche.stop)

    def _estado(self, entry, root, **kw):
        return self.estados.get(entry.get("session"), "terminal")

    def vivos(self, nombre, cantidad):
        log = os.path.join(self.gestiones[nombre], "inbox", ".lanzar", "log")
        with open(log, "a", encoding="utf-8") as f:
            for i in range(cantidad):
                sid = f"{nombre}-{i}"
                self.estados[sid] = "vivo"
                f.write(json.dumps({"id": sid, "session": sid,
                                    "ticket": "T-" + sid}) + "\n")

    def filas(self, nombre, filas):
        gestion = self.gestiones.get(nombre) or os.path.join(
            self.tmp.name, nombre + "-gestion")
        with open(os.path.join(gestion, "epic-Q", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    @staticmethod
    def fila(ticket, dep="-"):
        return (f"| {ticket} algo | pm/q | {dep} | pending 2026-11-24 "
                "| - | - | 2026-11-24 |\n")

    def ticket(self, nombre, ticket, archivo):
        cuerpo = f"# {ticket}\n\n## Files\n\n- `{archivo}`\n"
        with open(os.path.join(self.gestiones[nombre], "epic-Q", "tickets",
                               ticket + ".md"), "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def decidir(self, nombre, tope=12):
        return wake_nucleo.puede_lanzar(
            self.gestiones[nombre], tope=tope,
            gestiones=[self.gestiones["a"], self.gestiones["b"]])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_bloqueadas_por_dependencia_no_son_demanda_y_se_presta(self):
        """Rojo sin el fix: B con pending bloqueadas no frena el préstamo a A."""
        self.vivos("a", 6)
        self.vivos("b", 1)
        self.filas("a", [self.fila("QA-1")])
        self.ticket("a", "QA-1", "scripts/qa.py")
        self.filas("b", [self.fila("QB-1", "depende: QB-9"),
                         self.fila("QB-2", "depende: QB-9"),
                         self.fila("QB-3", "depende: QB-9")])
        for ticket in ("QB-1", "QB-2", "QB-3"):
            self.ticket("b", ticket, "scripts/" + ticket.lower() + ".py")
        puede, motivo = self.decidir("a")
        self.assertTrue(puede)
        self.assertIsNone(motivo)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_un_lanzable_en_b_devuelve_la_parte_justa(self):
        """B con un ticket lanzable salvo por el cupo frena a A (como hoy)."""
        self.vivos("a", 6)
        self.vivos("b", 1)
        self.filas("a", [self.fila("QA-1")])
        self.ticket("a", "QA-1", "scripts/qa.py")
        self.filas("b", [self.fila("QB-1")])
        self.ticket("b", "QB-1", "scripts/qb.py")
        puede, motivo = self.decidir("a")
        self.assertFalse(puede)
        self.assertEqual(motivo, "parte justa llena (6/6) y b espera")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_tope_de_maquina_ninguno_lanza(self):
        self.vivos("a", 6)
        self.vivos("b", 6)
        for nombre in ("a", "b"):
            puede, motivo = self.decidir(nombre)
            self.assertFalse(puede)
            self.assertEqual(motivo, "sin cupo de máquina (12/12)")


if __name__ == "__main__":
    unittest.main()
