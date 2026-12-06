"""Candado TIEMPOS-JUNIT: el trinquete de tiempos lee el JUnit.

Los tiempos salen del `time` de cada `testcase` (o del JSONL) por el lector
único de GATE-JUNIT-FALLOS; se juzga la mediana de las últimas 5 corridas.
Primera fase: solo aviso, con el nombre del test y su mediana; con menos de
5 corridas no hay aviso. Los topes por clase viven en `[tiempos]` del
`.scrum.toml` del proyecto; sin configuración rige el tope propio (10 ms).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))

import gate.boundary as frontera  # noqa: E402
from gate import runner as dw_gate  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def junit(segundos, nombre="caso lento", archivo="pantallas.test.tsx"):
    """JUnit de fixture con un test a `segundos` (en vez de dormir)."""
    return ('<?xml version="1.0"?>'
            '<testsuite tests="1" failures="0" errors="0" skipped="0">'
            f'<testcase classname="{archivo}" name="{nombre}" '
            f'time="{segundos}"/></testsuite>')


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class TiemposJUnitTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.base = Path(temporal.name)
        self.proyecto = self.base / "app"
        self.proyecto.mkdir()
        self.gestion = self.base / "gestion"
        self.gestion.mkdir()
        self.scratch = self.base / "temporal"
        (self.scratch / "reports").mkdir(parents=True)
        self.config("")

    def config(self, extra):
        config_local(self.proyecto).write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest"\n'
            'junit = "reports/junit.xml"\n' + extra, encoding="utf-8")

    def historial(self):
        ruta = self.gestion / ".sesiones" / frontera.DURACIONES
        return frontera.tiempos(str(ruta))

    def test_historial_duraciones_delega_en_el_lector_unico(self):
        ruta = self.base / "duraciones.jsonl"
        ruta.write_text("", encoding="utf-8")
        esperado = {"a.test.ts::uno": [8.0, 10.0, 12.0, 14.0, 30.0]}
        with patch.object(frontera, "tiempos", return_value=esperado) as lector:
            historial = frontera.historial_duraciones(ruta)
        lector.assert_called_once_with(str(ruta))
        self.assertEqual(historial, esperado)

    def test_topes_vienen_del_scrum_toml_y_agent_relay_conserva_el_suyo(self):
        self.assertEqual(frontera.topes_tiempo(str(self.proyecto)),
                         {"defecto": 10, "por_clase": {}})
        self.config('[tiempos]\n'
                    'tope_ms = 10\n'
                    '[tiempos.por_clase]\n'
                    '"pantallas.test.tsx" = 100\n')
        self.assertEqual(frontera.topes_tiempo(str(self.proyecto)),
                         {"defecto": 10.0, "por_clase": {"pantallas.test.tsx": 100.0}})

if __name__ == "__main__":
    unittest.main()
