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
        self.comunes = base / "comunes"
        self.comunes.mkdir()
        self.scratch = base / "temporal"
        (self.scratch / "reports").mkdir(parents=True)
        self.conjunto("datos", VERDE)
        self.config()
        self.filas = []

    def config(self, junit=True):
        lineas = [f'gestion = "{self.gestion}"',
                  'gate = "python3 adapters/gate/python_unittest.py correr '
                  '--junit reports/junit.xml -- discover -s scripts/tests"']
        if junit:
            lineas.append('junit = "reports/junit.xml"')
        config_local(self.proyecto).write_text("\n".join(lineas) + "\n", encoding="utf-8")

    def conjunto(self, nombre, xml):
        (self.scratch / "reports" / f"{nombre}.xml").write_text(xml, encoding="utf-8")
        return frontera._leer_junit(str(self.scratch), f"reports/{nombre}.xml", str(self.proyecto))

    def _git(self, *args):
        if any(str(a).endswith("^{tree}") for a in args):
            return "ARBOL"
        if any("--git-common-dir" in str(a) for a in args):
            return str(self.comunes)
        return "TIP"

    def _corre(self, codigo=0, politica=None, salida=""):
        with patch.multiple(dw_gate, git=self._git, _commit=lambda *_: "TIP",
                            _carga_1m=lambda: 0.0, _verdes=lambda *_a, **_k: False,
                            _registrar_gate=lambda _p, f: self.filas.append(f)), \
             patch.object(dw_gate.sys, "stdout", new=io.StringIO()), \
             patch.object(dw_gate, "_verificar_gate",
                          return_value=(codigo, politica, salida)):
            try:
                dw_gate.gate(str(self.proyecto), "SHA")
            except ValueError as exc:
                return str(exc)
        return None

    def test_junit_declarado_y_ausente_es_rojo_sin_resultados(self):
        mensaje = self._corre(0, (None, ["junit declarado y no generado"]))
        fila = self.filas[-1]
        self.assertIn("sin resultados", mensaje)
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["motivo"], "sin-resultados")
        self.assertIsNone(fila["tests"])
        self.assertFalse(dw_gate.verde(fila))

    def test_junit_vacio_es_rojo_sin_resultados(self):
        resumen, avisos = self.conjunto("vacio", VACIO)
        self._corre(0, (resumen, avisos))
        fila = self.filas[-1]
        self.assertEqual((fila["resultado"], fila["motivo"]), ("rojo", "sin-resultados"))
        self.assertEqual(fila["tests"]["corridos"], 0)

    def test_junit_invalido_no_se_cuenta_como_verde(self):
        (self.scratch / "reports" / "malo.xml").write_text("<no-xml", encoding="utf-8")
        resumen, avisos = frontera._leer_junit(str(self.scratch), "reports/malo.xml",
                                             str(self.proyecto))
        self.assertIsNone(resumen)
        self._corre(0, (resumen, avisos))
        self.assertEqual(self.filas[-1]["motivo"], "sin-resultados")

    def test_rojo_nombra_fallos_y_trae_el_conteo(self):
        resumen, avisos = self.conjunto("rojo", ROJO)
        self._corre(1, (resumen, avisos))
        fila = self.filas[-1]
        self.assertEqual(fila["resultado"], "rojo")
        self.assertEqual(fila["fallos"], ["a > dos"])
        self.assertEqual(fila["tests"]["corridos"], 2)
        self.assertEqual(fila["tests"]["fallidos"], 1)

    def test_gate_cero_con_fallo_en_el_junit_es_rojo(self):
        resumen, avisos = self.conjunto("rojo", ROJO)
        self._corre(0, (resumen, avisos))
        self.assertEqual(self.filas[-1]["resultado"], "rojo")

    def test_verde_toma_el_conteo_del_junit(self):
        resumen, avisos = self.conjunto("verde", VERDE)
        self.assertIsNone(self._corre(0, (resumen, avisos)))
        fila = self.filas[-1]
        self.assertEqual((fila["resultado"], fila["tests"]), ("ok", CONTEO))
        self.assertTrue(dw_gate.verde(fila))

    def test_sin_junit_es_error_y_no_deja_resultado(self):
        # Candado 1 JUNIT-OBLIGATORIO: ni verde ni rojo con conteo inventado.
        self.config(junit=False)
        mensaje = self._corre(0)
        self.assertIn("junit", mensaje)
        self.assertIn(".agent-relay/proyecto.toml", mensaje)
        self.assertEqual(self.filas, [])

    def test_junit_sobre_el_tope_no_aporta_tiempos(self):
        grande = ('<testsuite tests="1" failures="0" errors="0" skipped="0">'
                  '<testcase classname="a" name="lento" time="0.1">'
                  '<system-out>' + "x" * (20 * 1024 * 1024 + 1) +  # relay-gate TOP_BYTES
                  '</system-out></testcase></testsuite>')
        jsonl = self.gestion / ".sesiones" / "duraciones.jsonl"
        antes = jsonl.read_text(encoding="utf-8") if jsonl.exists() else ""
        resumen, avisos = self.conjunto("grande", grande)
        self.assertIsNone(resumen)
        self.assertEqual([a for a in avisos if "demasiado grande" in a], avisos)
        despues = jsonl.read_text(encoding="utf-8") if jsonl.exists() else ""
        self.assertEqual(despues, antes)  # ni un tiempo nuevo del XML grande

    def test_un_solo_parseo_por_corrida(self):
        # Enmienda 1: resultado y tiempos salen de UN parseo del JUnit.
        # Tras el puente (RUST-41) el parseo vive en el binario: la costura
        # es una sola llamada `junit.leer` por corrida (el doble unitario
        # la proyecta sin proceso; integración usa el binario real).
        llamadas = []
        real = frontera._puerta

        def contando(carga):
            if carga.get("op") == "junit.leer":
                llamadas.append(carga.get("ruta"))
            return real(carga)

        with patch.object(frontera, "_puerta", side_effect=contando):
            resumen, _ = self.conjunto("uno", VERDE)
        self.assertEqual(resumen["tests"], 3)
        self.assertEqual(len(llamadas), 1, llamadas)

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
