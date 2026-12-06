"""Candados GATE-RESULTADO-UNICO: conteo y fallos salen de un solo lector.

Sin JUnit declarado el gate da error y no deja fila (JUNIT-OBLIGATORIO);
con `junit` declarado, ausente/inválido/vacío es rojo de infraestructura
(`sin-resultados`), nunca verde. Un rojo nombra los fallos del JUnit.
"""
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from gate import runner as dw_gate  # noqa: E402
import gate.boundary as frontera  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

VERDE = ('<?xml version="1.0"?><testsuite tests="3" failures="0" errors="0" skipped="0">'
         '<testcase classname="a" name="uno" time="0.1"/>'
         '<testcase classname="a" name="dos" time="0.2"/>'
         '<testcase classname="a" name="tres" time="0.3"/></testsuite>')
ROJO = ('<?xml version="1.0"?><testsuite tests="2" failures="1" errors="0" skipped="0">'
        '<testcase classname="a" name="uno" time="0.1"/>'
        '<testcase classname="a" name="dos" time="0.2">'
        '<failure message="boom">boom</failure></testcase></testsuite>')
VACIO = ('<?xml version="1.0"?><testsuite tests="0" failures="0" errors="0" '
         'skipped="0"></testsuite>')
CONTEO = {"corridos": 3, "fallidos": 0, "errores": 0, "saltados": 0}


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class ResultadoUnicoTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.proyecto = base / "app"
        self.proyecto.mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        config_local(self.proyecto).write_text(f'gestion = "{self.gestion}"\n', encoding="utf-8")

    def test_barrido_muestra_el_conteo_del_junit(self):
        # Alcance 5: la fila de costos trae `junit` aunque `tests` venga vacío.
        import sweep.sweep as barrido
        fila = {"proyecto": self.proyecto.name, "pr": 7, "sha": "H", "resultado": "ok",
                "tests": None, "junit": {"tests": 3, "fallidos": 0, "errores": 0}}
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(json.dumps(fila) + "\n", encoding="utf-8")
        self.assertEqual(barrido._gate_resumen(str(self.proyecto), 7, "H"), "gate ok 3/0/0")


if __name__ == "__main__":
    unittest.main()
