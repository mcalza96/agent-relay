"""Candado INTEGRAR-REGISTRA: la PR de la línea y el registro sin suite.

- `_pr_abierta_de_linea` encuentra la PR en cualquier recibo (incluso
  cerrado/descartado) y prefiere el más reciente. Qué PR re-registra `integrar`
  vive en Rust desde RUST-90-ESTADO (relay-request::integrar_reglas::pr_a_registrar).
- `registro.register_pr` no corre suite ni encola (REGISTRO-SIN-SUITE).

Todo con dobles salvo el worktree de la línea, que sale de `worktree_fixture`
(repo plantilla creado una vez y clonado; por eso la fixture es `@integracion`).
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import lines as dw_lineas; from worktree import state as dw_nucleo; from worktree import register as dw_registro  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from integracion import integracion  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402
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

    def _recibo(self, **extra):
        data = {k: self.entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(status="delivered", commit=COMMIT, linea="n")
        data.update(extra)
        inbox.write_request(str(dw_nucleo.receipt(self.root, self.entry["id"])), data)
        return data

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


class RegistroSinSuiteTest(Fixture):
    def _registrar(self):
        self._recibo()
        observado = {"pr": 7, "pr_repo": "owner/app",
                     "pr_branch": "pm/n", "pr_head": HEAD}
        with patch.object(dw_registro, "_entry", return_value=self.entry), \
             patch.object(dw_registro, "_exigir_linea_solo_codigo", return_value=None), \
             patch.object(dw_registro, "_pedidos_de_pr", return_value=[]), \
             patch.object(dw_registro, "_pr_registration", return_value=observado), \
             patch.object(dw_registro, "git", return_value=""), \
             patch.object(dw_registro, "_traer_revision", return_value=None), \
             patch.object(dw_registro, "_cambia_matriz_harness", return_value=False), \
             patch.object(dw_registro, "_rechazo_congela", return_value=None), \
             patch.object(dw_registro, "_ancestor", return_value=True), \
             patch.object(dw_registro, "_rojo_sin_fix", return_value=None), \
             patch("board.status.frenar", return_value=("ok", "")), \
             patch("gate.queue.encolar", return_value={"id": "G-9"}) as encola, \
             patch("worktree.register._cupo_despliegue", return_value=1), \
             patch.object(pr_watch, "pull_identity", return_value={"pr_head": HEAD}), \
             patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()), \
             patch("worktree.register._aviso_despliegue", return_value=""), \
             patch.object(dw_registro, "_avisar_pr_al_po", return_value=None):
            data = dw_registro.register_pr(self.root, self.entry["id"], 7, HEAD,
                                           via_linea=True)
        return data, encola

    def test_registro_no_encola_ni_corre_suite(self):
        # REGISTRO-SIN-SUITE: registrar-pr valida y registra; no encola nada.
        data, encola = self._registrar()
        encola.assert_not_called()
        self.assertEqual(data["pr_head"], HEAD)
        self.assertNotEqual(data.get("status"), "gate-encolado")


if __name__ == "__main__":
    unittest.main()
