"""Candado FRONTERA-CERO-OPENCODE (rojo sin el fix).

(a) el núcleo del lanzador no recibe atributos inyectados desde `adapters/`;
(b) el adapter no define funciones públicas fuera de la lista blanca;
(c) el stub `wake.py --pm` entrega exactamente la misma salida que `relay wake`.
"""
import ast
import contextlib
import importlib.util
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = os.path.abspath(os.path.join(HERE, "..", ".."))
SCRIPTS = os.path.join(RAIZ, "scripts")
ADAPTER = os.path.join(RAIZ, "adapters", "opencode")

import gate.boundary as frontera  # noqa: E402
import cli.wake as wake  # noqa: E402  (stub del adapter)
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

_spec = importlib.util.spec_from_file_location("wake_cli_frontera_cero", str(script("wake")))
wake_cli = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(wake_cli)

CANDADO_GLOBAL = True


def _fuente(relativo):
    with open(os.path.join(RAIZ, relativo), encoding="utf-8") as f:
        return f.read()


class FronteraCeroOpencodeTest(unittest.TestCase):
    def test_nucleo_sin_parches_del_adapter(self):
        lanzar = _fuente(script("lanzar"))
        adapter = _fuente("adapters/opencode/lanzar.py")
        for nombre in ("_is_session_failed", "_fallback_session_id", "_reconcile_claims"):
            self.assertNotIn("nucleo." + nombre + " =", adapter,
                             f"el adapter inyecta {nombre} en el núcleo")
            self.assertNotIn("sys.modules[\"lanzar_nucleo\"]", adapter)
            self.assertNotIn("def " + nombre + "(", lanzar)
            self.assertIn("_puerto_lecturas", lanzar)
        self.assertIn("getattr(", lanzar)

    def test_adapter_sin_publicas_fuera_de_la_blanca(self):
        blanca = frontera._blanca(Path(RAIZ)) | {"main"}
        for nombre in sorted(os.listdir(ADAPTER)):
            if not nombre.endswith(".py"):
                continue
            arbol = ast.parse(_fuente("adapters/opencode/" + nombre))
            publicas = {n.name for n in arbol.body
                        if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
                        and not n.name.startswith("_")}
            self.assertEqual(publicas - blanca, set(),
                             f"{nombre} expone {sorted(publicas - blanca)}")

    def test_stub_pm_entrega_la_misma_salida(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = os.path.join(tmp, "inbox")
            os.makedirs(root)
            with open(os.path.join(root, "PM-x.md"), "w", encoding="utf-8") as f:
                f.write("# PM-x\n")
            import json
            import sqlite3
            with open(os.path.join(root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
                json.dump({}, f)
            db = os.path.join(tmp, "opencode.db")
            con = sqlite3.connect(db)
            con.executescript(
                "create table session_v2 (id text, parent_id text, title text, directory text,"
                " time_archived int, time_busy int, time_idle int, time_created int);"
                "create table session_message (session_id text, type text, time_created int, data text);")
            con.commit()
            con.close()
            wake.DB = db
            wake_cli._driver().DB = db
            argv = ["--pm", root]

            def salida(fn):
                out = io.StringIO()
                with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
                    rc = fn(list(argv))
                return rc, out.getvalue()

            esperado = salida(wake_cli.main)
            class _R:
                returncode = 0
            r = _R()

            def delegar(cmd, **kw):
                self.assertEqual(cmd[2], "wake")
                r.returncode = wake_cli.main(cmd[3:])
                return r

            with mock.patch("subprocess.run", delegar):
                obtenido = salida(wake.main)
            self.assertEqual(obtenido, esperado)


if __name__ == "__main__":
    unittest.main()
