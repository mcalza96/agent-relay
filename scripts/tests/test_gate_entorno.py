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
from worktree_fixture import cleanup, init_desde_plantilla, lento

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
                codigo, salida = gate._correr_en_temporal(str(repo), head, "true")
            self.assertEqual(codigo, 0)
            self.assertTrue(set(captured) <= set(gate.ENTORNO_SUITE) | {
                "VERIFICAR_COMMIT_LOCK_DIR", "GATE_COLA_TURNO_HIJO"}, captured.keys())
            self.assertFalse(set(keys) & captured.keys())

    @lento("worktree temporal real de git: el gate crea ahí el directorio del JUnit")
    def test_el_temporal_trae_el_directorio_del_junit(self):
        """JUNIT-CREA-DIR: rojo sin el fix; el checkout del gate no traía `reports/`
        y todo gate incremental salía `sin-resultados` (G-653 a G-656, 2026-11-26)."""
        from dw import contrato
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            head = init_desde_plantilla(repo)
            self.addCleanup(cleanup, repo)
            with patch.object(contrato, "junit", return_value="reports/junit.xml"):
                codigo, _ = gate._correr_en_temporal(str(repo), head, "test -d reports")
            self.assertEqual(codigo, 0)

    @lento("worktree temporal real de git: el gate corre el adapter de la skill")
    def test_el_adapter_del_gate_sale_de_la_skill(self):
        """ADAPTER-DESDE-SKILL: rojo sin el fix; el gate corría el adapter del árbol
        probado y una rama sin él daba «can't open file» (G-653 a G-656, 2026-11-26)."""
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            head = init_desde_plantilla(repo)
            self.addCleanup(cleanup, repo)
            codigo, _ = gate._correr_en_temporal(str(repo), head, "test -f adapters/gate/python_unittest.py")
            self.assertEqual(codigo, 0)


if __name__ == "__main__":
    unittest.main()
