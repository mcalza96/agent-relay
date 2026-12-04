"""SISTEMA-SIN-RESPUESTA: tres candados sobre los remitentes que no son sesión.

1. `send --to <sistema>` falla al tiro, nombra al PO y no crea el buzón.
2. Al leer (`read`, `pending`, hook), un mensaje de sistema dice a quién
   consultar; uno de un PM no lleva el aviso.
3. Ningún `send(root, ..., "<literal>")` del código usa un remitente literal
   fuera de `inbox.SISTEMA` (la lista única).
"""
import ast
import contextlib
import io
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
import messaging.mailbox as inbox  # noqa: E402

CANDADO_GLOBAL = True  # recorre scripts/ con AST; el gate incremental lo corre siempre

SUFIJO = "(sistema: no se responde; consultas a {po})"
# Los once literales que hoy firman mensajes de sistema en el código.
LITERALES = frozenset({"check", "wake", "barrido", "lanzador", "registrar-pr",
                       "vigilante", "gate-cola", "mergear", "aprobar",
                       "dev_worktree", "pr-watch"})


class SistemaSinRespuestaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = self.tmp.name
        os.makedirs(os.path.join(base, ".agent-relay"))
        with open(os.path.join(base, ".agent-relay", "proyecto.toml"), "w", encoding="utf-8") as f:
            f.write('[roles.po]\nbuzon = "claude"\n')  # PO de config, no el default
        self.root = os.path.join(base, "inbox")
        os.makedirs(self.root)
        fondo = mock.patch.object(inbox.proyectos, "suelto")
        fondo.start()
        self.addCleanup(fondo.stop)

    def cli(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = inbox.main(list(argv))
        return code, out.getvalue(), err.getvalue()

    def test_send_a_sistema_falla_al_tiro_nombrando_al_po(self):
        """Sin registro y sin dev vivo: la pista es el PO, no una sugerencia difusa."""
        prohibido = AssertionError("un destino de sistema no debe consultar devs")
        with mock.patch.object(inbox, "_dev_buzon_vivo", side_effect=prohibido):
            for destino in sorted(inbox.SISTEMA):
                with self.subTest(destino=destino):
                    code, _, err = self.cli("send", self.root, "--to", destino,
                                            "--from", "PM-x", "[aviso] hola")
                    self.assertNotEqual(code, 0)
                    self.assertIn(f"{destino} es un remitente de sistema y no recibe mensajes; "
                                  f"escribe a claude", err)
                    self.assertFalse(os.path.exists(os.path.join(self.root, f"{destino}.md")))

    def test_read_solo_avisa_en_mensajes_de_sistema(self):
        inbox.send(self.root, "PM-urgencias", "check", "[aviso] 3 envíos a check perdidos",
                   clase="estado")
        inbox.send(self.root, "PM-urgencias", "PM-ejecutable", "[aviso] ya respondido")
        esperado = SUFIJO.format(po="claude")
        lineas = inbox.read(self.root, "PM-urgencias").splitlines()
        i_check = next(i for i, l in enumerate(lineas) if "from check" in l)
        i_pm = next(i for i, l in enumerate(lineas) if "from PM-ejecutable" in l)
        self.assertTrue(lineas[i_check + 1].endswith(esperado), lineas[i_check + 1])
        self.assertNotIn(esperado, lineas[i_pm + 1])
        self.assertEqual(inbox.read(self.root, "PM-urgencias").count(esperado), 1)

    def test_pending_y_hook_llevan_el_mismo_aviso(self):
        inbox.send(self.root, "PM-urgencias", "barrido", "[aviso] hay trabajo", clase="estado")
        esperado = SUFIJO.format(po="claude")
        self.assertTrue(inbox.pending(self.root, "PM-urgencias").endswith(esperado))
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-urgencias"}):
            code, out, err = self.cli("hook", self.root)
        self.assertEqual((code, err), (0, ""))
        self.assertIn(esperado, out)
        self.assertIn("no se responde", out)

    def test_todo_remitente_literal_de_send_esta_en_sistema(self):
        """Candado estructural: AST, no texto, para no confundir docstrings."""
        self.assertTrue(LITERALES <= set(inbox.SISTEMA))
        encontrados = {}
        for base, dirs, files in os.walk(SCRIPTS):
            dirs[:] = [d for d in dirs if d != "tests" and not d.startswith(".")]
            for nombre in sorted(files):
                if not nombre.endswith(".py"):
                    continue
                ruta = os.path.join(base, nombre)
                with open(ruta, encoding="utf-8") as f:
                    arbol = ast.parse(f.read(), filename=ruta)
                for nodo in ast.walk(arbol):
                    if not isinstance(nodo, ast.Call):
                        continue
                    func = nodo.func
                    nombre_func = (func.id if isinstance(func, ast.Name) else
                                   func.attr if isinstance(func, ast.Attribute) else None)
                    if nombre_func != "send":
                        continue
                    literal = None
                    if (len(nodo.args) >= 3 and isinstance(nodo.args[2], ast.Constant)
                            and isinstance(nodo.args[2].value, str)):
                        literal = nodo.args[2].value
                    else:
                        literal = next((kw.value.value for kw in nodo.keywords
                                        if kw.arg == "sender" and isinstance(kw.value, ast.Constant)
                                        and isinstance(kw.value.value, str)), None)
                    if literal is not None:
                        encontrados.setdefault(literal, []).append(
                            f"{os.path.relpath(ruta, SCRIPTS)}:{nodo.lineno}")
        self.assertTrue(encontrados, "el candado no encontró ningún send: pase vacuo")
        fuera = {lit: lugares for lit, lugares in encontrados.items()
                 if lit not in inbox.SISTEMA}
        self.assertEqual(fuera, {}, f"remitentes literales fuera de inbox.SISTEMA: {fuera}")


if __name__ == "__main__":
    unittest.main()
