#!/usr/bin/env python3
"""EN-MAIN-UNA-LECTURA: un `rev-list` por repo y evaluación, no uno por recibo.

Candado: con `subprocess.run` contado y 20 recibos de un mismo repo, derivar el
estado de 20 filas lanza a lo más 1 proceso git (hoy lanza 20). Segundo assert:
mismo veredicto que `merge-base` para un SHA en main, uno fuera y uno abreviado.
Los git son dobles: ningún test lanza un git real; `@integracion` (RUST-64)
porque derivar alcanza `trailer.ticket_de_pedido` sin doble unitario (D-329)
y corre contra el binario relay de verdad.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = os.path.dirname(os.path.abspath(__file__))
import board.status as status  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


@lento('ticket_de_pedido sale del binario relay de verdad')
@integracion  # RUST-64: derivar alcanza `trailer.ticket_de_pedido` sin doble unitario (D-329)
class EnMainUnaLecturaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"))
        self.proj = os.path.join(self.tmp.name, "proj")
        os.makedirs(os.path.join(self.proj, ".git"))  # marcador para el doble de git
        env = patch.dict(os.environ, {"SCRUM_GESTION": self.gestion})
        env.start()
        self.addCleanup(env.stop)
        self.ancestros = []  # SHAs completos que `origin/main` contendría
        self.llamadas = []   # argv de cada subprocess.run, en orden
        git = patch.object(status.subprocess, "run", side_effect=self._git)
        git.start()
        self.addCleanup(git.stop)

    def _git(self, args, **kw):
        self.llamadas.append(list(args))
        if "rev-list" in args:
            return type("R", (), {"returncode": 0,
                                  "stdout": "".join(a + "\n" for a in self.ancestros)})()
        # `merge-base --is-ancestor <sha> origin/main`: resuelve abreviados por
        # prefijo, igual que git, y falla si el prefijo es ambiguo.
        sha = args[-2]
        candidatos = [a for a in self.ancestros if a.startswith(sha.lower())]
        return type("R", (), {"returncode": 0 if len(candidatos) == 1 else 1})()

    def tablero(self, tickets):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write(CABECERA + "".join(
                f"| {t} algo | pm/x | — | in progress | - | - | 2026-11-25 |\n"
                for t in tickets))

    def recibo(self, ticket, sha):
        pid = f"{ticket}--PM-x--20261126000000-{sha[:8]}"
        datos = {"id": pid, "ticket": ticket, "project": self.proj,
                 "commit": sha, "status": "delivered", "gestion": self.gestion}
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump(datos, f)

    def preparar_20(self):
        tickets = [f"T-{i:02d}" for i in range(20)]
        self.ancestros = [f"{i + 1:040x}" for i in range(20)]
        self.tablero(tickets)
        for ticket, sha in zip(tickets, self.ancestros):
            self.recibo(ticket, sha)
        return tickets

    def test_20_filas_del_mismo_repo_lanzan_a_lo_mas_un_proceso_git(self):
        tickets = self.preparar_20()
        with status.con_ascendientes():
            estados = [status.estado_derivado(t, self.gestion, self.root)
                       for t in tickets]
        self.assertEqual(estados, ["closed"] * 20)
        self.assertLessEqual(len(self.llamadas), 1)
        self.assertEqual(len(self.llamadas), 1)
        self.assertIn("rev-list", self.llamadas[0])

    def test_migrar_de_20_filas_usa_una_sola_lectura_de_git(self):
        tickets = self.preparar_20()
        cambios = status.migrar(self.gestion, self.root)
        self.assertEqual(len(cambios), len(tickets))
        self.assertTrue(all("→ closed" in c for c in cambios))
        self.assertEqual(len(self.llamadas), 1)
        self.assertIn("rev-list", self.llamadas[0])

    def test_mismo_veredicto_que_merge_base_en_main_fuera_y_abreviado(self):
        en_main, fuera, abreviado = "a" * 40, "f" * 40, "b" * 12
        self.ancestros = [en_main, "b" * 40, "c" * 40]
        shas = [en_main, fuera, abreviado]
        with status.con_ascendientes():
            agrupados = [status.en_main({"commit": s, "project": self.proj})
                         for s in shas]
        aislados = [status.en_main({"commit": s, "project": self.proj})
                    for s in shas]  # sin ámbito: camino `merge-base` de siempre
        self.assertEqual(agrupados, [True, False, True])
        self.assertEqual(agrupados, aislados)
        self.assertEqual(sum("rev-list" in a for a in self.llamadas), 1)
        self.assertEqual(sum("merge-base" in a for a in self.llamadas), 3)

    def test_una_lectura_por_repo_y_por_evaluacion(self):
        self.ancestros = ["a" * 40]
        otro = os.path.join(self.tmp.name, "otro")
        os.makedirs(os.path.join(otro, ".git"))
        datos = [{"commit": "a" * 40, "project": p} for p in (self.proj, otro)]
        with status.con_ascendientes():
            for _ in range(2):
                self.assertTrue(all(status.en_main(d) for d in datos))
        self.assertEqual(sum("rev-list" in a for a in self.llamadas), 2)
        with status.con_ascendientes():
            self.assertTrue(status.en_main(datos[0]))
        self.assertEqual(sum("rev-list" in a for a in self.llamadas), 3)


if __name__ == "__main__":
    unittest.main()
