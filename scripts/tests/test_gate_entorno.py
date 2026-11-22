"""El proceso de suite recibe solo el entorno de ejecución permitido."""
import contextlib
import io
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from integracion import integracion

import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import gate


@integracion
class GateEntornoTest(unittest.TestCase):
    def test_ignora_controles_exportados_y_usa_allowlist(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            subprocess.run(["git", "init", "-q", str(repo)], check=True)
            subprocess.run(["git", "-C", str(repo), "-c", "user.name=t", "-c",
                            "user.email=t@t", "commit", "--allow-empty", "-qm", "base"], check=True)
            head = subprocess.run(["git", "-C", str(repo), "rev-parse", "HEAD"],
                                  check=True, capture_output=True, text=True).stdout.strip()
            keys = ("SCRUM_GESTION", "AGENT_RELAY_BUZON", "OPENCODE_DB", "CODEX_TEST", "JUNIT_MODE",
                    "SCRUM_TEST_GATE_LOG", "SCRUM_TEST_RED")
            injected = {key: "must-not-pass" for key in keys}
            captured = {}
            original = gate._correr_con_tope
            def inspecciona(args, cwd, env, tope):
                captured.update(env)
                return original(args, cwd, env, tope)
            out = io.StringIO()
            with patch.dict(os.environ, injected), patch.object(gate, "_correr_con_tope", side_effect=inspecciona), contextlib.redirect_stdout(out):
                result = gate._correr_en_temporal(str(repo), head, "true")
            self.assertEqual(result, 0)
            self.assertTrue(set(captured) <= set(gate.ENTORNO_SUITE) | {
                "VERIFICAR_COMMIT_LOCK_DIR", "SCRUM_SUITE_SLOT", "SCRUM_SUITE_HIJA"}, captured.keys())
            self.assertFalse(set(keys) & captured.keys())


if __name__ == "__main__":
    unittest.main()
