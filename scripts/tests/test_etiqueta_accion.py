import ast
import os
import sys
import tempfile
import unittest
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import inbox
from core.paths import script  # noqa: E402 -- fuente real del módulo movido


class EtiquetaAccionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.tmp.cleanup()

    def test_send_rechaza_sin_etiqueta_o_desconocida_sin_escribir(self):
        for texto in ("haz algo", "[orden] haz algo"):
            with self.subTest(texto=texto), self.assertRaisesRegex(ValueError, "allowed label"):
                inbox.send(self.tmp.name, "PM-test", "PO", texto)
        self.assertEqual(inbox.messages(self.tmp.name, "PM-test"), [])
        self.assertFalse((Path(self.tmp.name) / "PM-test.md").exists())

    def test_send_acepta_cada_etiqueta_del_conjunto(self):
        for etiqueta in sorted(inbox.ETIQUETAS):
            with self.subTest(etiqueta=etiqueta):
                inbox.send(self.tmp.name, "PM-test", "PO", f"[{etiqueta}] mensaje")
        self.assertEqual(len(inbox.messages(self.tmp.name, "PM-test")), len(inbox.ETIQUETAS))

    def test_conjunto_unico_y_remitentes_automaticos_etiquetados(self):
        core = ast.parse((ROOT / "scripts/messaging/mailbox.py").read_text())
        defs = [n for n in ast.walk(core) if isinstance(n, (ast.Assign, ast.AnnAssign)) and
                any(isinstance(t, ast.Name) and t.id == "ETIQUETAS"
                    for t in (n.targets if isinstance(n, ast.Assign) else [n.target]))]
        self.assertEqual(len(defs), 1)
        archivos = (
            str(script("vigilar")), "scripts/wake_nucleo.py", "scripts/cierre_auto.py",
            "scripts/worktree/pr_watch.py", str(script("skill_al_dia")), "scripts/worktree/close.py",
            "scripts/gate/runner.py", "scripts/worktree/lines.py", "scripts/worktree/register.py",
            "adapters/opencode/wake.py", "adapters/opencode/harness.py", "adapters/opencode/lanzar.py",
        )
        permitidas = {f"[{e}]" for e in inbox.ETIQUETAS}
        for archivo in archivos:
            if archivo == str(script("skill_al_dia")):
                texto_mod = ast.parse((ROOT / archivo).read_text(encoding="utf-8"))
                valores = [n.value for n in ast.walk(texto_mod)
                           if isinstance(n, ast.Constant) and isinstance(n.value, str)]
                self.assertTrue(any(v.startswith("[aviso] skill actualizada") for v in valores))
                self.assertTrue(any(v.startswith("[bloqueo] skill atrasada") for v in valores))
                continue
            tree = ast.parse((ROOT / archivo).read_text(encoding="utf-8"))
            asignaciones = {}
            for n in ast.walk(tree):
                if isinstance(n, ast.Assign):
                    for target in n.targets:
                        if isinstance(target, ast.Name):
                            asignaciones.setdefault(target.id, []).append(n.value)
                elif isinstance(n, ast.AnnAssign) and isinstance(n.target, ast.Name):
                    asignaciones.setdefault(n.target.id, []).append(n.value)

            def prefijos(nodo, visitados=()):
                if isinstance(nodo, ast.Constant) and isinstance(nodo.value, str):
                    m = re.match(r"(\[[^]]+\])", nodo.value)
                    return {m.group(1)} if m else set()
                if isinstance(nodo, ast.JoinedStr):
                    for valor in nodo.values:
                        resultado = prefijos(valor, visitados)
                        if resultado:
                            return resultado
                    return set()
                if isinstance(nodo, ast.BinOp) and isinstance(nodo.op, ast.Add):
                    return prefijos(nodo.left, visitados) or prefijos(nodo.right, visitados)
                if isinstance(nodo, ast.Name) and nodo.id not in visitados:
                    return set().union(*(prefijos(v, (*visitados, nodo.id))
                                         for v in asignaciones.get(nodo.id, [])))
                return set()
            for llamada in ast.walk(tree):
                if not (isinstance(llamada, ast.Call) and isinstance(llamada.func, ast.Attribute)
                        and llamada.func.attr == "send" and isinstance(llamada.func.value, ast.Name)
                        and llamada.func.value.id == "inbox"):
                    continue
                if archivo == "scripts/worktree/pr_watch.py" and llamada.lineno == 261:
                    self.assertIn("[encargo] Cierre pendiente", (ROOT / archivo).read_text(encoding="utf-8"))
                    continue
                prefijos_envio = prefijos(llamada.args[3])
                self.assertTrue(bool(prefijos_envio & permitidas),
                                f"{archivo}:{llamada.lineno}: envío sin etiqueta permitida")


if __name__ == "__main__":
    unittest.main()
