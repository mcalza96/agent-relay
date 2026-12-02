"""CONFIG-TOMLLIB: gestion lee la config con tomllib, no con un parser a mano.

Candados del ticket (fila 9 de BUGS-PRE-REFACTOR):
1. M-322: un `\\"` dentro del valor de gate sobrevive intacto.
2. Clase JUNIT: gate en la raíz y preview_env bajo [project].
3. Ningún `re.compile` sobre claves de config en gestion.py (comprobado por AST).
"""
import ast
import os
import sys
import tempfile
import tomllib
import unittest

import core.config as gestion
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

SCRIPTS = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
GESTION_PY = os.path.join(SCRIPTS, "core/config.py")
CLAVES_CONFIG = ("gestion", "gate", "preview_env", "relay", "modelo", "asistente_dueno")


class ConfigTomllibTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = tmp.name

    def _escribir(self, texto):
        with open(str(config_local(self.repo)), "w", encoding="utf-8") as f:
            f.write(texto)

    def test_gate_con_comillas_escapadas_es_el_valor_de_tomllib(self):
        texto = 'gate = "node x.cjs tsc \\"npx tsc --noEmit\\""\n'
        self._escribir(texto)
        esperado = tomllib.loads(texto)["gate"]
        self.assertEqual(esperado, 'node x.cjs tsc "npx tsc --noEmit"')
        self.assertEqual(gestion.gate(self.repo), esperado)

    def test_gate_raiz_y_preview_env_bajo_project_igual_que_tomllib(self):
        texto = 'gate = "make gate"\n\n[project]\npreview_env = [".env"]\n'
        self._escribir(texto)
        datos = tomllib.loads(texto)
        self.assertEqual(gestion.gate(self.repo), datos["gate"])
        self.assertEqual(gestion.preview_env(self.repo), datos["project"]["preview_env"])

    def test_gestion_no_compila_regex_de_config(self):
        with open(GESTION_PY, encoding="utf-8") as f:
            arbol = ast.parse(f.read())
        nombradas = set()
        for nodo in ast.walk(arbol):
            if isinstance(nodo, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                nombradas.add(nodo.name)
            elif isinstance(nodo, ast.Assign):
                nombradas.update(t.id for t in nodo.targets if isinstance(t, ast.Name))
            elif isinstance(nodo, ast.AnnAssign) and isinstance(nodo.target, ast.Name):
                nombradas.add(nodo.target.id)
        for nombre in ("_KEY_RE", "_GATE_RE", "_GATE_LISTA_RE"):
            self.assertNotIn(nombre, nombradas, f"{nombre} ya no debe existir")
        for nodo in ast.walk(arbol):
            if not isinstance(nodo, ast.Call):
                continue
            fn = nodo.func
            if not (isinstance(fn, ast.Attribute) and fn.attr == "compile"
                    and isinstance(fn.value, ast.Name) and fn.value.id == "re"):
                continue
            patron = nodo.args[0] if nodo.args else None
            texto = patron.value if isinstance(patron, ast.Constant) else ""
            self.assertFalse(any(c in str(texto) for c in CLAVES_CONFIG),
                             "gestion.py no debe compilar regex sobre claves de config")


if __name__ == "__main__":
    unittest.main()
