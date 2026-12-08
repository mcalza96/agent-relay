"""MOTOR-REVISAR: static pins that outlive `worktree/review.py`.

`revisar` is native (`crates/relay-engine/tests/revisar_aplicar.rs`,
`crates/relay-cli/tests/dev_worktree_cli.rs`); brakes, authorization and
validation live in `crates/relay-engine/tests/revisar.rs`. What stays here:
the single `frenos_del_pm` call in `_sign_payload` and the doctrine text.
"""
import ast
from pathlib import Path
import unittest

import tests  # noqa: E402,F401 — guard de protocolo y el aislamiento


class MotorRevisarTest(unittest.TestCase):
    def test_un_solo_juez(self):
        # Bridge shape (RUST-61 R4): the single brake computation is one
        # `frenos_del_pm(...)` call site, inside `_sign_payload` (the payload
        # `exigir` judges); the binary owns the decision.
        raiz = Path(__file__).resolve().parents[3]
        rutas = (sorted((raiz / "worktree").glob("*.py"))
                 + sorted(raiz.glob("*.py")))
        halladas = []
        for ruta in rutas:
            arbol = ast.parse(ruta.read_text())
            for nodo in ast.walk(arbol):
                if not isinstance(nodo, ast.Call):
                    continue
                nombre = nodo.func.id if isinstance(nodo.func, ast.Name) else (
                    nodo.func.attr if isinstance(nodo.func, ast.Attribute) else "")
                if nombre == "frenos_del_pm":
                    halladas.append((ruta.name, nodo.lineno))
        self.assertEqual(len(halladas), 1, halladas)
        self.assertEqual(halladas[0][0], "approvals.py")
        payload = next(n for n in ast.walk(ast.parse((raiz / "worktree/approvals.py").read_text()))
                       if isinstance(n, ast.FunctionDef) and n.name == "_sign_payload")
        self.assertTrue(payload.lineno <= halladas[0][1] <= payload.end_lineno)

    def test_doctrina_nombra_el_comando(self):
        texto = (Path(__file__).resolve().parents[4] / "SKILL.md").read_text()
        regla = texto.split("2. **The PM verifies tests", 1)[1].split("3. **Verdict rule", 1)[0]
        self.assertIn("revisar <id> ok|devuelve", regla)


if __name__ == "__main__":
    unittest.main()
