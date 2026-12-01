"""ROLES-AL-LLAMAR: el buzón del rol se resuelve al usarlo, nunca al importar.

1. Candado rojo: `wake_nucleo` se importa ANTES de configurar `[roles.po]`; si
   `atender_cuota` usara la constante capturada al import, el aviso no llegaría
   al buzón configurado después.
2. Candado de la clase: ninguna asignación a nivel de módulo en `scripts/`
   puede llamar a `roles.<algo>()` (AST, sin ejecutar los módulos).
"""
import ast
import datetime
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")

# Candado global: recorre scripts/; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

import tests  # noqa: E402, F401 -- activa el aislamiento y el protocolo de tests
import core.roles as roles  # noqa: E402, F401 -- fachada: la config se lee en cada llamada
import wakeup.wake_loop as wake_nucleo  # noqa: E402 -- importado antes de configurar el buzón


class RolesAlLlamarTest(unittest.TestCase):
    def test_cuota_lee_el_buzon_configurado_despues_del_import(self):
        with tempfile.TemporaryDirectory() as gestion:
            os.makedirs(os.path.join(gestion, ".agent-relay"))
            with open(os.path.join(gestion, ".agent-relay", "proyecto.toml"),
                      "w", encoding="utf-8") as f:
                f.write('[roles.po]\nbuzon = "X"\n')
            with tempfile.TemporaryDirectory() as tmp:
                root = os.path.join(tmp, "inbox")
                os.makedirs(root)
                enviados = []
                ahora = datetime.datetime(2026, 11, 24, 12, 0,
                                          tzinfo=datetime.timezone.utc)
                hasta = ahora + datetime.timedelta(hours=1)
                with mock.patch.dict(os.environ, {"SCRUM_GESTION": gestion}):
                    self.assertTrue(wake_nucleo.atender_cuota(
                        root, "codex", hasta, ["sid-1"], ahora=ahora,
                        enviar=lambda r, to, sender, texto: enviados.append(to)))
                self.assertIn("X", enviados)

    def test_ninguna_asignacion_de_modulo_llama_a_roles(self):
        hallados = []
        for dirpath, dirnames, nombres in os.walk(SCRIPTS):
            dirnames[:] = sorted(d for d in dirnames
                                 if d != "tests" and not d.startswith(".")
                                 and d != "__pycache__")
            for nombre in sorted(nombres):
                if not nombre.endswith(".py"):
                    continue
                ruta = os.path.join(dirpath, nombre)
                with open(ruta, encoding="utf-8") as f:
                    arbol = ast.parse(f.read(), filename=ruta)
                for nodo in arbol.body:
                    if not isinstance(nodo, (ast.Assign, ast.AnnAssign)):
                        continue
                    for llamada in ast.walk(nodo.value):
                        if (isinstance(llamada, ast.Call)
                                and isinstance(llamada.func, ast.Attribute)
                                and isinstance(llamada.func.value, ast.Name)
                                and llamada.func.value.id == "roles"):
                            hallados.append(
                                f"{os.path.relpath(ruta, SCRIPTS)}:{nodo.lineno}: "
                                f"roles.{llamada.func.attr}()")
        self.assertEqual(hallados, [])


if __name__ == "__main__":
    unittest.main()
