"""FOCO-UNA-ENTRADA: candados (rojos sin el fix) de la entrada única del ancla.

1. `relay` detecta el módulo de anclas sin exigir `def hook(`.
2. `focus.py` ya no define el hook ni lee `PM_LINE`: solo delega en `relay ancla`.
3. opencode no trae `_foco_pendiente`/`_con_foco`: sus NUDGE usan el despertar común.
4. `relay ancla` imprime los flags del ancla propia (D6: tope de 12 KB / 60 líneas).
5. Candado estructural: solo `relay ancla` compone/imprime anclas en adapters y en el hook.
"""
import ast
import contextlib
import glob
import importlib.util
import io
import os
import sys
from pathlib import Path
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.abspath(os.path.join(HERE, ".."))
REPO = os.path.abspath(os.path.join(SCRIPTS, ".."))

import tests  # noqa: F401, E402 -- aísla la gestión de la máquina en los tests
import cli.relay as relay  # noqa: E402
from core import turn  # noqa: E402 -- CORTE-CAPAS-ENTRADAS
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def modulo_repo(nombre, ruta, alias):
    """Carga el .py del repo, no el de la skill instalada (puede estar viejo)."""
    spec = importlib.util.spec_from_file_location(alias, ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[alias] = mod
    spec.loader.exec_module(mod)
    assert os.path.abspath(mod.__file__) == ruta, mod.__file__
    return mod


def fuente(ruta):
    with open(ruta, encoding="utf-8") as f:
        return f.read()


PROYECTO = """# Objetivo del proyecto

**Level:** project
**State:** active

| Id | Kind | Scope | Human's words | Date | Supersedes | Status |
| --- | --- | --- | --- | --- | --- | --- |
| D-1 | objective | project | objetivo-del-proyecto | 2026-11-26 | — | in force |
"""


class FocoUnaEntradaTest(unittest.TestCase):
    def test_modulo_de_anclas_se_importa_por_su_destino(self):
        """Con el puente `focus.py` retirado, el ancla importa `board.focus`
        (antes: ModuleNotFoundError y el hook de SessionStart no inyectaba nada)."""
        from core import turn
        modulo = turn._modulo_anclas()
        self.assertEqual(modulo.__name__, "board.focus")
        self.assertTrue(hasattr(modulo, "anchor"))

    def test_deteccion_del_modulo_no_exige_hook(self):
        texto = (Path(SCRIPTS) / "core" / "turn.py").read_text(encoding="utf-8")
        arbol = ast.parse(texto)
        fn = next(n for n in ast.walk(arbol)
                  if isinstance(n, ast.FunctionDef) and n.name == "_modulo_anclas")
        compares = [ast.unparse(n) for n in ast.walk(fn) if isinstance(n, ast.Compare)]
        self.assertTrue(any("def anchor(" in c for c in compares), compares)
        self.assertFalse(any("def hook(" in c for c in compares), compares)

    def test_focus_sin_hook_propio_ni_pm_line(self):
        texto = fuente(str(script("focus")))
        self.assertNotIn("def hook(", texto)
        self.assertNotIn("PM_LINE", texto)
        focus = modulo_repo("focus", str(script("focus")), "candado_focus")
        with mock.patch.object(turn, "ancla_texto", return_value="ANCLA-DE-RELAY") as espia:
            salida = io.StringIO()
            with contextlib.redirect_stdout(salida):
                rc = focus.main(["hook", "/tmp/foco-inexistente"])
            self.assertEqual(rc, 0)
            self.assertIn("ANCLA-DE-RELAY", salida.getvalue())
            espia.assert_called_once()
        # Otros eventos siguen mudos: el alias no imprime nada por su cuenta.
        stdin = sys.stdin
        sys.stdin = io.StringIO('{"hook_event_name": "UserPromptSubmit"}')
        try:
            salida = io.StringIO()
            with contextlib.redirect_stdout(salida):
                focus.main(["hook", "/tmp/foco-inexistente"])
            self.assertEqual(salida.getvalue(), "")
        finally:
            sys.stdin = stdin

    def test_opencode_sin_ancla_propia_y_nudge_por_el_despertar(self):
        ruta_wake = os.path.join(REPO, "adapters", "opencode", "wake.py")
        texto = fuente(ruta_wake)
        for nombre in ("_foco_pendiente", "_con_foco", "focus.anchor_pm("):
            self.assertNotIn(nombre, texto, nombre)
        wake = modulo_repo("wake", ruta_wake, "candado_wake")
        db = mock.MagicMock()
        db.execute.return_value.fetchone.return_value = None  # sesión nueva
        with mock.patch.object(wake._focus(), "con_foco", return_value="DEL-RELAY") as comun, \
                mock.patch.object(wake._nucleo(), "dispatch", return_value=True) as nucleo:
            self.assertTrue(wake._dispatch(db, "/root/inbox", "PM-x", "sid", "aviso",
                                          lambda sid, texto: True))
            preparar = nucleo.call_args.kwargs["preparar"]
            self.assertIn("DEL-RELAY", preparar("aviso"))
            comun.assert_called_once()

    def test_tope_del_ancla_se_hace_cumplir_en_relay_ancla(self):
        with tempfile.TemporaryDirectory() as base:
            gestion = os.path.join(base, "g")
            foco = os.path.join(gestion, "focus")
            os.makedirs(os.path.join(foco, "lines"))
            os.makedirs(os.path.join(gestion, "inbox"))
            os.makedirs(os.path.join(gestion, "epic-Q", "tickets"))
            with open(str(config_local(base)), "w", encoding="utf-8") as f:
                f.write('gestion = "g"\n')
            grande = PROYECTO.replace("objetivo-del-proyecto", "x" * 13000)
            with open(os.path.join(foco, "PROJECT.md"), "w", encoding="utf-8") as f:
                f.write(grande)
            with open(os.path.join(gestion, "epic-Q", "STATUS.md"), "w", encoding="utf-8") as f:
                f.write("# STATUS Q\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                        "|---|---|---|---|---|---|---|\n")
            salida = io.StringIO()
            with contextlib.redirect_stdout(salida):
                rc = relay.main(["ancla", foco])
            self.assertEqual(rc, 0)
            texto = salida.getvalue()
            self.assertIn("<!-- " + os.path.join(os.path.realpath(foco), "PROJECT.md") + " -->",
                          texto)
            self.assertIn("[ancla] PROJECT.md:", texto)
            self.assertIn("anchor is", texto)  # el flag del tope de D6

    def test_solo_relay_ancla_compone_anclas_en_adapters_y_focus(self):
        prohibidas = {"anchor", "anchor_pm", "ancla_texto", "ancla_con_pendientes"}
        hallados = []
        patron = os.path.join(REPO, "adapters", "**", "*.py")
        for ruta in sorted(glob.glob(patron, recursive=True)):
            arbol = ast.parse(fuente(ruta), filename=ruta)
            for nodo in ast.walk(arbol):
                if not isinstance(nodo, ast.Call):
                    continue
                func = nodo.func
                nombre = func.attr if isinstance(func, ast.Attribute) else (
                    func.id if isinstance(func, ast.Name) else None)
                if nombre in prohibidas:
                    hallados.append(f"{os.path.relpath(ruta, REPO)}:{nodo.lineno}: {nombre}()")
        texto_focus = fuente(str(script("focus")))
        arbol = ast.parse(texto_focus)
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.FunctionDef) and nodo.name == "hook":
                hallados.append(f"{script('focus')}:{nodo.lineno}: def hook()")
        self.assertEqual(hallados, [])


if __name__ == "__main__":
    unittest.main()
