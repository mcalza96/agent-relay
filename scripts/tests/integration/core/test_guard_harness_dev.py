"""HARNESS-DEV-CONFIG (dueño 2026-12-08): lanzar con un --harness distinto del de
`[roles.dev]` se bloquea fuera de la sesión del PO; sin --harness pasa."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

LIB = os.path.abspath(os.path.join(os.path.dirname(__file__),
                                   "../../../../adapters/lib/regla_harness_dev.js"))


@integracion
@unittest.skipUnless(shutil.which("node"), "node no está instalado")
@lento('node real: lote de harness-dev')
class HarnessDevTest(unittest.TestCase):
    def test_otro_harness_se_bloquea_y_sin_harness_pasa(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, ".agent-relay").mkdir()
            Path(tmp, ".agent-relay", "proyecto.toml").write_text(
                '[roles.pm]\nharness = "codex"\n\n[roles.dev]\nharness = "opencode"\n')
            casos = ["relay inbox lanzar /g --pm PM-x --ticket T --prompt p --harness claude",
                     "relay inbox lanzar /g --pm PM-x --ticket T --prompt p --harness=opencode",
                     "relay inbox lanzar /g --pm PM-x --ticket T --prompt p",
                     "echo --harness claude"]
            script = (f"const g = await import({json.dumps(LIB)}); const out=[g.harnessDev(process.argv[2])];"
                      "for (const c of JSON.parse(process.argv[1])) { try { g.enforceHarnessDev("
                      "'/tmp/no-write', {tool:'shell', sessionID:'s', input:{command:c}}, process.argv[2]);"
                      " out.push('pasa'); } catch(e) { out.push(e.message.split(' (')[0] + ' ' +"
                      " e.message.split('(')[1].split(')')[0]); } } console.log(JSON.stringify(out));")
            salida = subprocess.check_output(["node", "--input-type=module", "-e", script,
                                              json.dumps(casos), tmp], text=True, timeout=60)
        self.assertEqual(json.loads(salida), ["opencode", "bloqueado: harness-dev --harness claude",
                                              "pasa", "pasa", "pasa"])


if __name__ == "__main__":
    unittest.main()
