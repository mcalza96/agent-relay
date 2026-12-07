"""MOTOR-CANDADOS-AL-INTEGRAR: los asserts borrados se revisan al integrar en línea.

La condición vive en `integrable.exigir` (MOTOR-RETENER): `integrate` la llama una
sola vez y el rechazo sale con el texto de `gate._candados_borrados`. El motivo
`--candados-ok` de `dev_worktree.py integrar` se escribe en el recibo antes de
integrar. Todo con repos temporales y dobles, sin red ni checkout operativo.
"""
import ast
import contextlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

AQUI = Path(__file__).resolve().parents[2]

from gate import runner as dw_gate  # noqa: E402
from worktree import integrable as integrable; from worktree import lines as lineas; from worktree import state as nucleo  # noqa: E402
import cli.dev_worktree as dev_worktree  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from integracion import salta_en_rapido  # noqa: E402
from worktree_fixture import lento  # noqa: E402

PID = "T-CAND--PM-test--001"
TEST = "test('a', () => {\n  assert.ok(x > 0, 'positivo');\n  expect(y).toBe(1);\n});\n"


def git(repo, *args):
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True,
                          check=True).stdout.strip()


def commit(repo, files, msg):
    for path, text in files.items():
        full = os.path.join(repo, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w", encoding="utf-8") as f:
            f.write(text)
        git(repo, "add", path)
    git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", msg)
    return git(repo, "rev-parse", "HEAD")


@salta_en_rapido
class MotorCandadosAlIntegrarTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.root = str(base / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.proyecto = base / "app"
        self.proyecto.mkdir()
        git(str(self.proyecto), "init", "-q", "-b", "main")
        self.base = commit(str(self.proyecto), {"lib/a.test.ts": TEST}, "base")
        git(str(self.proyecto), "update-ref", "refs/remotes/origin/main", self.base)
        self.entry = {"id": PID, "project": str(self.proyecto), "ticket": "T-CAND",
                      "pm": "PM-test", "linea": "L"}
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        patch.object(lineas, "_entry", lambda root, rid: dict(self.entry)).start()
        patch("core.projects.suelto").start()

    def con_borrado(self):
        git(str(self.proyecto), "checkout", "-qb", "pr")
        return commit(str(self.proyecto),
                      {"lib/a.test.ts": TEST.replace("  expect(y).toBe(1);\n", "")},
                      "borra aserción")

    def sin_borrado(self):
        git(str(self.proyecto), "checkout", "-qb", "pr")
        return commit(str(self.proyecto),
                      {"lib/nuevo.test.ts": "test('n', () => {\n  assert.ok(1);\n});\n"},
                      "agrega test")

    def recibo(self, **campos):
        datos = {"id": PID, "project": str(self.proyecto), "status": "delivered",
                 "commit": self.base, **campos}
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)

    def leer(self):
        return json.loads(nucleo.receipt(self.root, PID).read_text())

    def integrar_doble(self):
        """`integrate` hasta el final sin merge real: la integra queda en el recibo."""
        pila = contextlib.ExitStack()
        pila.enter_context(patch.object(lineas, "_idle"))
        # RUST-66 3a/2: `destino` reads the real line record (Rust bridge).
        registro = Path(self.root) / ".lineas" / "L.json"
        registro.parent.mkdir(exist_ok=True)
        registro.write_text(json.dumps({"linea": "L", "directory": str(self.proyecto)}))
        pila.enter_context(patch.object(lineas, "line",
                                        return_value={"linea": "L", "directory": str(self.proyecto)}))
        pila.enter_context(patch.object(lineas, "_pr_de_linea", return_value=None))
        pila.enter_context(patch.object(lineas, "_commit", return_value=self.base))
        pila.enter_context(patch.object(lineas, "_ancestor", return_value=True))
        pila.enter_context(patch.object(lineas, "git", return_value="b" * 40))
        pila.enter_context(patch.object(lineas, "_aplicado_en_linea", return_value=(None, "fuera")))
        return pila

    @lento("git real: repo temporal con origin/main y un commit que borra una aserción")
    def test_borra_assert_sin_motivo_no_integra(self):
        cabeza = self.con_borrado()
        self.recibo(commit=cabeza)
        with self.integrar_doble():
            with self.assertRaisesRegex(ValueError, "candados: el PR borra"):
                lineas.integrate(self.root, PID, "")
        self.assertEqual(self.leer()["status"], "delivered")
        self.assertNotIn("linea_integrada", self.leer())

    @lento("git real: repo temporal con origin/main y un commit que borra una aserción")
    def test_con_motivo_en_el_recibo_integra(self):
        cabeza = self.con_borrado()
        self.recibo(commit=cabeza, candados_ok="limpieza aprobada")
        with patch.object(integrable._gate, "_candados_borrados",
                          wraps=dw_gate._candados_borrados) as revisar:
            with self.integrar_doble():
                integrado = lineas.integrate(self.root, PID, "")
        revisar.assert_called_once_with(str(self.proyecto), cabeza, "limpieza aprobada")
        self.assertEqual(integrado["linea_integrada"], "b" * 40)
        self.assertEqual(self.leer()["candados_ok"], "limpieza aprobada")

    @lento("git real: repo temporal con origin/main y CLI de integrar con doble de lineas")
    def test_cli_integrar_candados_ok_escribe_el_recibo(self):
        integrable._gate  # el PR cablea _gate en integrable: sin el fix falla aquí
        cabeza = self.con_borrado()
        self.recibo(commit=cabeza)
        vistos = []

        def integrar(root, pedido, db):
            vistos.append(json.loads(nucleo.receipt(root, pedido).read_text()))
            return {"linea_integrada": "b" * 40}

        with patch.object(lineas, "integrate", side_effect=integrar):
            self.assertEqual(dev_worktree.main(
                ["integrar", self.root, "--pedido", PID,
                 "--candados-ok", "limpieza aprobada"]), 0)
        self.assertEqual(vistos[0]["candados_ok"], "limpieza aprobada")
        self.assertEqual(self.leer()["candados_ok"], "limpieza aprobada")

    @lento("git real: repo temporal con origin/main y un commit sin borrados")
    def test_sin_borrados_no_cambia_nada(self):
        cabeza = self.sin_borrado()
        self.recibo(commit=cabeza)
        with self.integrar_doble():
            integrado = lineas.integrate(self.root, PID, "")
        self.assertEqual(integrado["linea_integrada"], "b" * 40)
        self.assertNotIn("candados_ok", self.leer())

    @lento("git real: el setUp arma el repo temporal que exige el protocolo de tests")
    def test_la_condicion_vive_en_integrable(self):
        raiz = AQUI.parent
        self.assertNotIn("_candados_borrados", (raiz / "worktree/lines.py").read_text())
        arbol = ast.parse((raiz / "worktree/integrable.py").read_text(encoding="utf-8"))
        exigir = next(n for n in ast.walk(arbol)
                      if isinstance(n, ast.FunctionDef) and n.name == "exigir")
        llamadas = [n for n in ast.walk(exigir) if isinstance(n, ast.Call)
                    and getattr(n.func, "attr", "") == "_candados_borrados"]
        self.assertEqual(len(llamadas), 1)


if __name__ == "__main__":
    unittest.main()
