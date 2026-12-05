"""GUARD-COMUN-HARNESS: excepción de merge directo del PO y subagente Agent.

Los dos criterios se prueban contra el hook real de Claude (node + payload por
stdin) y un gestión temporal: el guard compartido decide igual que el de
opencode, sin instalar nada en ~/.claude ni en ~/.codex.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from integracion import integracion
from worktree_fixture import lento

RAIZ = Path(__file__).resolve().parents[4]
HOOK_CLAUDE = RAIZ / "adapters" / "claude" / "hook.js"

# El adapter traduce el payload; la entrada `guard` es la misma que instala harness.py.
GUARD_JS = r"""
import { pathToFileURL } from "node:url";
const [ruta] = process.argv.slice(1);
const g = await import(pathToFileURL(ruta).href);
g.default.guard();
"""

MERGE = "gh pr merge 42 --match-head-commit 4b16a57d"
FORZAR = "AGENT_RELAY_SESION=s1 python3 relay.py skill_al_dia /g/inbox --forzar"


def _entorno(root, buz=None):
    env = dict(os.environ)
    env["SCRUM_GESTION"] = str(root)
    env.pop("AGENT_RELAY_BUZON", None)
    if buz is not None:
        env["AGENT_RELAY_BUZON"] = buz
    return env


def _claude(root, payload, buz=None):
    return subprocess.run(
        ["node", "--input-type=module", "-e", GUARD_JS, str(HOOK_CLAUDE)],
        input=json.dumps(payload), capture_output=True, text=True, timeout=60,
        cwd=str(RAIZ), env=_entorno(root, buz))


class _Temporal(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="guard-comun-")
        self.root = Path(self._tmp.name)
        (self.root / "inbox").mkdir()
        self.proyecto = self.root / "proyecto"
        self.proyecto.mkdir()

    def tearDown(self):
        self._tmp.cleanup()

    def _bash(self, cmd, buz=None):
        payload = {"tool_name": "Bash", "tool_input": {"command": cmd},
                   "cwd": str(self.proyecto), "session_id": "ses-prueba"}
        return _claude(self.root, payload, buz)


@integracion
@lento('node real: hook de Claude y roles.py contra una gestión temporal')
class MergeDirectoPoTest(_Temporal):
    """El merge directo solo pasa desde el PO y con --match-head-commit."""

    CASOS = [
        (MERGE, "PO", "merge-directo-po"),
        ("gh pr merge 42", "PO", None),
        (MERGE, "PM-ejecutable", None),
        (MERGE, "dev-GUARD-COMUN-HARNESS", None),
        (FORZAR, "PO", "skill-forzar-po"),
        (FORZAR, "PM-ejecutable", None),
    ]

    def test_noche_on_se_bloquea_incluso_al_po(self):
        salida = self._bash("relay noche on /g/inbox --hasta 07:40", "PO")
        self.assertEqual(salida.returncode, 2, salida.stderr)
        self.assertIn("bloqueado: noche-solo-dueno", salida.stderr)

    def test_solo_el_po_integra_a_main(self):
        log = self.root / "inbox" / ".bloqueos.log"
        for cmd, buz, registro in self.CASOS:
            with self.subTest(cmd=cmd, buz=buz):
                salida = self._bash(cmd, buz)
                if registro is None:
                    self.assertEqual(salida.returncode, 2, salida.stderr)
                    self.assertIn("bloqueado: integrar-a-main", salida.stderr)
                    continue
                self.assertEqual(salida.returncode, 0, salida.stderr)
                self.assertNotIn("bloqueado:", salida.stderr)
                self.assertIn(f" {registro}\n", log.read_text(encoding="utf-8"))


@integracion
@lento('node real: hook de Claude con la herramienta Agent')
class SubagenteAgentTest(_Temporal):
    """Un subagente con rol de PM o dev se bloquea también en Claude."""

    def _agente(self, descripcion):
        payload = {"tool_name": "Agent", "tool_input": {
            "description": descripcion, "prompt": "x"}, "session_id": "ses-prueba"}
        return _claude(self.root, payload)

    def test_pm_y_dev_se_bloquean(self):
        for descripcion in ("PM verifica el ticket", "dev one-shot GUARD-COMUN-HARNESS"):
            with self.subTest(descripcion=descripcion):
                salida = self._agente(descripcion)
                self.assertEqual(salida.returncode, 2, salida.stderr)
                self.assertIn("bloqueado: subagente-rol", salida.stderr)

    def test_analisis_auxiliar_pasa(self):
        salida = self._agente("Atacante cifras y gates")
        self.assertEqual(salida.returncode, 0, salida.stderr)


if __name__ == "__main__":
    unittest.main()
