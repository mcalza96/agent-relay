"""Candados CONGELA-EN-CODIGO: el congelamiento declarado en decisiones/ lo cumple el código.

- `_congelamientos` solo trae decisiones con estado vigente o temporal que
  declaren `congela:`; caducada, parcial o reemplazada no congelan.
- `lanzar` rechaza un pedido cuyo `## Files` toque una ruta congelada,
  citando la decisión; el liberador (`congela-para`) sí se encola.
- El rechazo de registrar-pr por ruta congelada vive en Rust desde #1246.

Todo con dobles, sin procesos reales (protocolo-tests): reales son
`congela._congelamientos`, `congela._congelado`, `inbox._archivos_ticket`,
`inbox.lanzar` (rechazo y encolado).
"""
import glob
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import messaging.mailbox as inbox  # noqa: E402
from worktree import freeze as dw_congela  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

BASE = "a" * 40
HEAD = "b" * 40
MAIN = "c" * 40
DECISION = "congela-test-2026-11-21.md"


@integracion  # the Rust line check of `lanzar` reads a real git repo
@lento('subprocess: the fixture builds a real git repo for the native line check')
class CongelaEnCodigoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = str(base / "gestion")
        self.root = str(base / "gestion" / "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.root, ".lineas"))
        os.makedirs(os.path.join(self.gestion, "decisiones"))
        os.makedirs(os.path.join(self.gestion, "epic-cal", "tickets"))
        self.project = str(base / "proj")
        os.makedirs(self.project)
        config_local(self.project).write_text('gestion = "../gestion"\n')
        # The line check of `lanzar` (Rust) needs the line branch to exist.
        for args in (["init", "-q", "-b", "main"], ["commit", "-q", "--allow-empty", "-m", "base"],
                     ["branch", "pm/n"], ["update-ref", "refs/remotes/origin/main", "HEAD"]):
            subprocess.run(["git", "-C", self.project, "-c", "user.email=t@t", "-c", "user.name=t",
                            *args], check=True, capture_output=True)
        linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                 "project": os.path.realpath(self.project),
                 "branch": "pm/n", "base": BASE,
                 "gestion": self.gestion, "directory": "/wt-linea",
                 "status": "open"}
        Path(self.root, ".lineas", "n.json").write_text(json.dumps(linea))
        self._ticket("T-FREEZE", ["adapters/opencode/wake.py"])
        self._ticket("T-LIBRE", ["adapters/opencode/wake.py"])
        self._ticket("T-OTRO", ["scripts/x.py"])
        self._decision("vigente")
        self.difflines = []

    def _decision(self, estado):
        Path(self.gestion, "decisiones", DECISION).write_text(
            "# Congela de prueba\n\n"
            f"estado: {estado}\n\n"
            "congela: adapters/*/wake.py\n"
            "congela-para: T-LIBRE\n")

    def _ticket(self, ticket, archivos):
        lineas = "\n".join(f"- `{a}`" for a in archivos)
        Path(self.gestion, "epic-cal", "tickets", ticket + ".md").write_text(
            f"# {ticket}\n\n## Files\n\n{lineas}\n")

    def _prompt(self):
        p = Path(self.tmp.name) / "prompt.md"
        p.write_text("TO: dev-x\nhola\n")
        return str(p)

    def _lanzar(self, ticket):
        return inbox.lanzar(self.root, "PM-test", ticket, self._prompt(),
                            project=self.project, linea="n")

    def test_solo_vigente_o_temporal_congelan(self):
        for estado in ("vigente", "temporal", "vigente (prueba)"):
            self._decision(estado)
            self.assertEqual(len(dw_congela._congelamientos(self.gestion)), 1, estado)
        for estado in ("caducada", "caducada 2026-11-21", "parcial", "reemplazada", ""):
            self._decision(estado)
            self.assertEqual(dw_congela._congelamientos(self.gestion), [], estado)

    def test_congelado_cita_decision_y_glob(self):
        self._decision("vigente")
        msg = dw_congela._congelado(self.gestion, {"adapters/opencode/wake.py"}, "T-FREEZE")
        self.assertIn(DECISION, msg)
        self.assertIn("adapters/*/wake.py", msg)
        self.assertIn("adapters/opencode/wake.py", msg)

    def test_congelado_exime_dueno_y_liberador(self):
        self._decision("vigente")
        self.assertIsNone(dw_congela._congelado(self.gestion, {"adapters/opencode/wake.py"}, "T-LIBRE"))
        con_dueno = (Path(self.gestion, "decisiones", DECISION).read_text()
                     + "congela-dueño: T-FREEZE\n")
        Path(self.gestion, "decisiones", DECISION).write_text(con_dueno)
        self.assertIsNone(dw_congela._congelado(self.gestion, {"adapters/opencode/wake.py"}, "T-FREEZE"))

    def test_congelado_pasa_sin_toque_o_caducada(self):
        self._decision("vigente")
        self.assertIsNone(dw_congela._congelado(self.gestion, {"scripts/x.py"}, "T-FREEZE"))
        self.assertIsNone(dw_congela._congelado(self.gestion, set(), "T-FREEZE"))
        self._decision("caducada 2026-11-21")
        self.assertIsNone(dw_congela._congelado(self.gestion, {"adapters/opencode/wake.py"}, "T-FREEZE"))

    def test_lanzar_rechaza_pedido_que_toca_congelada(self):
        self._decision("vigente")
        with self.assertRaisesRegex(ValueError, r"congela-test.*adapters/\*/wake"):
            self._lanzar("T-FREEZE")
        self.assertEqual(glob.glob(os.path.join(self.root, ".lanzar", "*.json")), [])

    def test_lanzar_encola_liberador_y_sin_toque(self):
        self._decision("vigente")
        self.assertTrue(self._lanzar("T-LIBRE"))
        self.assertTrue(self._lanzar("T-OTRO"))
        self.assertEqual(len(glob.glob(os.path.join(self.root, ".lanzar", "*.json"))), 2)

    def test_lanzar_pasa_con_decision_caducada(self):
        self._decision("caducada 2026-11-21")
        self.assertTrue(self._lanzar("T-FREEZE"))


    def _entry(self, ticket):
        return {"id": "TQ--PM-test--001", "project": "/repo",
                "branch": "dev/TQ--PM-test--001", "base": BASE,
                "gestion": self.gestion, "directory": "/wt",
                "session": "ses_q", "ticket": ticket, "pm": "PM-test"}

    def git_falso(self, project, *args):
        if args[:1] == ("config",):
            return "git@github.com:owner/app.git\n"  # PR-UNICA-POR-CABEZA: origin válido
        if args[:2] == ("fetch", "origin"):
            return ""
        if args == ("rev-parse", "refs/remotes/origin/main"):
            return MAIN
        if args[0] == "merge-base":
            return BASE
        if args[0] == "diff":
            return "\n".join(self.difflines)
        raise AssertionError(f"git inesperado: {args}")


if __name__ == "__main__":
    unittest.main()
