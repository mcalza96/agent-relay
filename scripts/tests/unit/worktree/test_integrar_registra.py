"""Candado INTEGRAR-REGISTRA: la PR de la línea y el registro sin suite.

- `_pr_abierta_de_linea` encuentra la PR en cualquier recibo (incluso
  cerrado/descartado) y prefiere el más reciente. Qué PR re-registra `integrar`
  vive en Rust desde RUST-90-ESTADO (relay-request::integrar_reglas::pr_a_registrar).
- `registro.register_pr` no corre suite ni encola (REGISTRO-SIN-SUITE).

Todo con dobles salvo el worktree de la línea, que sale de `worktree_fixture`
(repo plantilla creado una vez y clonado; por eso la fixture es `@integracion`).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

import messaging.mailbox as inbox  # noqa: E402
from integracion import integracion  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree import lines as dw_lineas  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

BASE = "a" * 40
G = "b" * 40          # main sobre el que pasó el gate de la entrega
MAIN = "c" * 40       # origin/main avanzado
HEAD = "d" * 40       # cabeza de la línea (integra + sync)
COMMIT = "e" * 40     # commit entregado con gate verde
TREE = "f" * 40
MB = "1" * 40         # merge-base(main, HEAD)


@integracion
@lento("worktree real del fixture (cp -cR)")
class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = base / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        worktree_fixture.init_desde_plantilla(self.project)
        self.addCleanup(worktree_fixture.cleanup, self.project)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\njunit = "reports/junit.xml"\n'
            'compartidos = ["scripts/dev_worktree.py"]\n')
        self.gitdir = str(base / "gitdir")
        Path(self.gitdir).mkdir()
        self.linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                      "project": self.project, "branch": "pm/n", "base": BASE,
                      "gestion": str(self.gestion),
                      "directory": self.project, "status": "open"}
        (self.root / ".lineas" / "n.json").write_text(json.dumps(self.linea))
        self.entry = {"id": "T-1--PM-test--001", "project": self.project,
                      "branch": "dev/T-1", "base": BASE, "gestion": str(self.gestion),
                      "directory": str(base / "wt"), "session": "ses_T-1",
                      "linea": "n", "ticket": "T-1", "pm": "PM-test"}
        ticket = self.gestion / "epic-x" / "tickets"
        ticket.mkdir(parents=True)
        (ticket / "T-1.md").write_text("# T-1\n\nclase: mejora\n\n## Files\n\n- x.py\n")
        self.gates = self.gestion / ".sesiones" / "gates.jsonl"


class IntegrarRegistraTest(Fixture):
    def test_pr_de_linea_se_encuentra_en_recibo_cerrado(self):
        otro = dict(self.entry, id="T-0--PM-test--000")
        data = {k: otro[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(status="closed", pr=211, linea="n", commit=COMMIT)
        inbox.write_request(str(dw_nucleo.receipt(self.root, otro["id"])), data)
        self.assertEqual(dw_lineas._pr_abierta_de_linea(self.root, "n"), 211)

    def test_pr_abierta_de_linea_usa_el_recibo_mas_reciente(self):
        for pedido, pr, cuando in (("T-0--PM-test--000", 211, 1000),
                                   ("T-1--PM-test--001", 214, 2000)):
            data = {k: self.entry[k] for k in
                    ("id", "project", "branch", "base", "gestion", "directory", "session")}
            data.update(id=pedido, status="delivered", commit=COMMIT, linea="n", pr=pr)
            ruta = dw_nucleo.receipt(self.root, pedido)
            inbox.write_request(str(ruta), data)
            os.utime(ruta, (cuando, cuando))
        self.assertEqual(dw_lineas._pr_abierta_de_linea(self.root, "n"), 214)


if __name__ == "__main__":
    unittest.main()
