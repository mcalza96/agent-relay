"""GATE-PRESETS: presets del contrato del gate y propuesta de `install.py`.

Solo toca `install.py`, `dw/contrato.py` y las plantillas: ni suite completa ni
subprocesos (es test unitario, no de integración).
"""
import contextlib
import io
import shutil
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path
from unittest import mock

RAIZ = Path(__file__).resolve().parents[4]
import dist.install as install  # noqa: E402
from core import receipt_contract as contrato  # noqa: E402
import core.config as gestion  # noqa: E402

PLANTILLAS = RAIZ / "templates" / "gate"
PRESETS = ("go", "pytest", "unittest", "vitest")
TMP = "/private/var/folders/hh/n6ph22_16z76lctqg01rp6780000gn/T/opencode"


class GatePresetsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir=TMP)
        self.addCleanup(self.tmp.cleanup)
        self.proyecto = Path(self.tmp.name)

    def test_presets_pasan_por_contrato_sin_claves_ajenas(self):
        for nombre in PRESETS:
            with self.subTest(preset=nombre):
                datos = tomllib.loads((PLANTILLAS / f"{nombre}.toml").read_text(encoding="utf-8"))
                ajenas = [c for c in datos
                          if c not in contrato.CLAVES and c != contrato.TABLA_RENUNCIA]
                self.assertEqual(ajenas, [])

    def test_presets_declaran_o_renuncian_las_cinco_capacidades(self):
        for nombre in PRESETS:
            with self.subTest(preset=nombre):
                shutil.copy(PLANTILLAS / f"{nombre}.toml",
                            self.proyecto / contrato.RUTA_RESERVA)
                estados = contrato.matriz(str(self.proyecto))
                self.assertEqual(set(estados), set(contrato.CAPACIDADES))
                for capacidad, registro in estados.items():
                    self.assertIn(registro["estado"], ("declarada", "no-soporta"))
                    if registro["estado"] == "no-soporta":
                        self.assertTrue(registro["motivo"], f"{nombre}.{capacidad} sin motivo")
                (self.proyecto / contrato.RUTA_RESERVA).unlink()

    def test_gestion_gate_lee_la_fase_de_cada_preset(self):
        for nombre in PRESETS:
            with self.subTest(preset=nombre):
                shutil.copy(PLANTILLAS / f"{nombre}.toml",
                            self.proyecto / contrato.RUTA_RESERVA)
                datos = tomllib.loads((PLANTILLAS / f"{nombre}.toml").read_text(encoding="utf-8"))
                # gestion.gate() devuelve lista para `gate = [...]` (vitest) y
                # string para un comando único (los otros tres).
                self.assertEqual(gestion.gate(str(self.proyecto)), datos["gate"])
                (self.proyecto / contrato.RUTA_RESERVA).unlink()

    def test_humo_de_cada_preset_es_valido(self):
        self.assertEqual(install.validar_humo(), install.HUMO)
        self.assertEqual(set(install.HUMO), set(PRESETS))

    def test_verificado_sin_fecha_o_evidencia_rompe(self):
        for incompleto in ({"estado": "verificado", "evidencia": "sha=abcdef1234567890"},
                           {"estado": "verificado", "fecha": "2026-11-26"}):
            with self.subTest(registro=incompleto), \
                    mock.patch.dict(install.HUMO, {"go": dict(incompleto)}):
                with self.assertRaises(ValueError):
                    install.validar_humo()

    def test_pendiente_sin_ticket_rompe(self):
        with mock.patch.dict(install.HUMO, {"go": {"estado": "pendiente"}}):
            with self.assertRaises(ValueError):
                install.validar_humo()

    def test_detecta_ecosistema_por_archivos_de_la_raiz(self):
        casos = (
            ({"package.json": '{"devDependencies": {"vitest": "^2.0.0"}}'}, "vitest"),
            ({"pyproject.toml": '[tool.pytest.ini_options]\naddopts = "-q"\n'}, "pytest"),
            ({"pyproject.toml": '[project]\nname = "ejemplo"\n'}, "unittest"),
            ({"go.mod": "module ejemplo\n"}, "go"),
            ({}, None),
        )
        for archivos, esperado in casos:
            with self.subTest(archivos=sorted(archivos)):
                for nombre, texto in archivos.items():
                    (self.proyecto / nombre).write_text(texto, encoding="utf-8")
                self.assertEqual(install.detectar_ecosistema(self.proyecto), esperado)
                for nombre in archivos:
                    (self.proyecto / nombre).unlink()

    def test_vitest_propone_preset_y_matriz_sin_escribir_si_no_confirma(self):
        (self.proyecto / "package.json").write_text('{"devDependencies":{"vitest":"^2"}}')
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida), mock.patch("builtins.input", return_value="no"):
            self.assertFalse(install.proponer_gate(self.proyecto))
        texto = salida.getvalue()
        self.assertIn("Preset del gate (vitest)", texto)
        self.assertIn("npx vitest run --reporter=junit", texto)
        self.assertIn("Capacidades del gate", texto)
        for capacidad in contrato.CAPACIDADES:
            self.assertIn(f"{capacidad:12} pendiente", texto)
        self.assertFalse((self.proyecto / contrato.RUTA_RESERVA).exists())

    def test_escribe_solo_con_confirmacion_y_la_matriz_queda_declarada(self):
        (self.proyecto / "package.json").write_text('{"devDependencies":{"vitest":"^2"}}')
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida), mock.patch("builtins.input", return_value="sí"):
            self.assertTrue(install.proponer_gate(self.proyecto))
        escrito = (self.proyecto / contrato.RUTA_RESERVA).read_text(encoding="utf-8")
        self.assertIn("npx vitest run --reporter=junit", escrito)
        estados = contrato.matriz(str(self.proyecto))
        self.assertTrue(all(r["estado"] == "declarada" for r in estados.values()))
        self.assertIn("Capacidades del gate", salida.getvalue())

    def test_gate_ya_declarado_queda_intacto_y_no_pregunta(self):
        (self.proyecto / "package.json").write_text('{"devDependencies":{"vitest":"^2"}}')
        destino = self.proyecto / contrato.RUTA_RESERVA
        original = "# configuración previa\ngate = 'python3 -m unittest -q'\njunit = 'reports/junit.xml'\n"
        destino.write_text(original, encoding="utf-8")
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida), \
                mock.patch("builtins.input", side_effect=AssertionError("no debió preguntar")):
            self.assertFalse(install.proponer_gate(self.proyecto))
        self.assertEqual(destino.read_text(encoding="utf-8"), original)
        self.assertIn("no se toca la configuración", salida.getvalue())

    def test_sin_ecosistema_deja_gate_por_completar_y_muestra_lo_que_falta(self):
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida), mock.patch("builtins.input", return_value="no"):
            self.assertFalse(install.proponer_gate(self.proyecto))
        texto = salida.getvalue()
        self.assertIn("Preset del gate (sin ecosistema)", texto)
        self.assertIn('# gate = "<comando de la suite completa>"', texto)
        self.assertIn("Capacidades del gate", texto)
        for capacidad in contrato.CAPACIDADES:
            self.assertIn(f"{capacidad:12} pendiente", texto)


if __name__ == "__main__":
    unittest.main()
