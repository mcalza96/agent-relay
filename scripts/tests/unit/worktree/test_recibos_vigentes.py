#!/usr/bin/env python3
"""RECIBOS-VIGENTES: un solo lector de recibos y una sola definición de «terminal».

Candado AST, rojo sin el fix: ningún `glob` de `*.delivery` y ningún literal
`descartado`/`superseded` fuera del módulo del lector (`dw/nucleo.py`).
Los hallazgos del baseline son 13 globs, 7 listas y 1 literal suelto.
"""
from __future__ import annotations

import ast
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
RAIZ = HERE.parents[2]
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

import board.status as status  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario
from worktree_fixture import lento  # noqa: E402 -- RUST-64: ticket_de_pedido sale del binario
from worktree import state as nucleo  # noqa: E402

LECTOR = "state.py"
TERMINALES = ("descartado", "superseded")

# Los Files del ticket, salvo el lector (que sí puede glob y nombrar estados).
FICHEROS = tuple(RAIZ / r for r in (
    script("status"), script("lanzables"), "worktree/pr_watch.py", script("wake_nucleo"),
    "messaging/mailbox.py", "messaging/to_owner.py",
    "worktree/register.py", "worktree/preview.py", "worktree/lines.py",
))


def _arboles():
    for path in FICHEROS:
        yield path.name, ast.parse(path.read_text(encoding="utf-8"))


def _globs():
    """Llamadas con un patrón `*.delivery` como argumento."""
    return [f"{nombre}:{n.lineno}" for nombre, arbol in _arboles()
            for n in ast.walk(arbol) if isinstance(n, ast.Call)
            and any(isinstance(a, ast.Constant) and isinstance(a.value, str)
                    and "*.delivery" in a.value for a in n.args)]


def _literales():
    """(listas terminales con `superseded`, literales sueltos `descartado`)."""
    listas, sueltos = [], []
    for nombre, arbol in _arboles():
        padres = {hijo: padre for padre in ast.walk(arbol)
                  for hijo in ast.iter_child_nodes(padre)}
        for nodo in ast.walk(arbol):
            if not (isinstance(nodo, ast.Constant) and nodo.value in TERMINALES):
                continue
            padre = padres.get(nodo)
            if nodo.value == "superseded" and isinstance(padre, (ast.Set, ast.Tuple, ast.List)):
                listas.append(f"{nombre}:{nodo.lineno}")
            elif isinstance(padre, (ast.Set, ast.Tuple, ast.List)):
                continue  # lista que no define terminal de recibo (p. ej. OPO_TERMINAL)
            else:
                sueltos.append(f"{nombre}:{nodo.lineno}")
    return listas, sueltos


class CandadoLectorTest(unittest.TestCase):
    def test_sin_glob_de_recibos_fuera_del_lector(self):
        self.assertEqual(_globs(), [])

    def test_sin_listas_terminales_fuera_del_lector(self):
        listas, _ = _literales()
        self.assertEqual(listas, [])

    def test_sin_literales_sueltos_fuera_del_lector(self):
        _, sueltos = _literales()
        self.assertEqual(sueltos, [])

    def test_definicion_unica_en_el_lector(self):
        self.assertEqual(nucleo.SIN_ENTREGA, frozenset({"descartado", "superseded", "dropped"}))
        self.assertEqual(nucleo.FINAL, nucleo.SIN_ENTREGA | {"closed"})


@lento('ticket_de_pedido sale del binario relay de verdad')
@integracion  # RUST-64: `recibos`/`estado_derivado` alcanzan `trailer.ticket_de_pedido` sin doble unitario (D-329)
class RecibosVigentesTest(unittest.TestCase):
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
        self.en_main, self.contador = set(), 0
        git = patch.object(status.subprocess, "run", side_effect=self._git)
        git.start()
        self.addCleanup(git.stop)

    def _git(self, args, **kw):
        self.assertIn("merge-base", args)
        return type("R", (), {"returncode": 0 if args[-2] in self.en_main else 1})()

    def commit(self):
        self.contador += 1
        sha = f"{self.contador:040x}"
        self.en_main.add(sha)
        return sha

    def recibo(self, ticket, estado, *, commit=None):
        pid = f"{ticket}--PM-a--20261126000000-{self.contador}-{estado}"
        datos = {"id": pid, "ticket": ticket, "status": estado,
                 "commit": commit, "project": self.proj}
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)
        return pid

    def tablero(self, ticket, estado):
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"),
                  "w", encoding="utf-8") as f:
            f.write("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n"
                    f"| {ticket} titulo | pm/a | — | {estado} | PM-a | - | 2026-11-26 |\n")

    def ticket_partes(self, ticket):
        with open(os.path.join(self.gestion, "epic-x", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(f"# {ticket}\n\n## Partes\n\n- p1 — depende: —\n- p2 — depende: —\n")

    def test_status_recibos_devuelve_solo_recibos_con_entrega(self):
        self.recibo("T", "closed")
        self.recibo("T", "descartado")
        self.recibo("T", "superseded")
        self.recibo("T", "delivered")
        estados = [datos["status"] for _, datos, _ in status.recibos("T", self.root)]
        self.assertEqual(estados, ["closed", "delivered"])

    def test_cerrado_y_descartado_deriva_closed(self):
        sha = self.commit()
        self.tablero("T", "in progress")
        self.recibo("T", "closed", commit=sha)
        self.recibo("T", "descartado")
        self.assertEqual(status.estado_derivado("T", self.gestion, self.root), "closed")

    def test_parte_descartada_no_cuenta_como_entregada(self):
        self.tablero("T", "pending")
        self.ticket_partes("T")
        self.recibo("T", "descartado", commit=self.commit())
        self.assertEqual(status.siguiente_parte("T", self.gestion, self.root),
                         ("p1", True, []))


if __name__ == "__main__":
    unittest.main()
