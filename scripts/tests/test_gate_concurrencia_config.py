#!/usr/bin/env python3
"""Candado GATE-CONCURRENCIA-3: `gate_concurrencia` se lee de config.toml.

Nivel máquina (`~/.agent-relay/config.toml`, sección `[topes]`) porque los
turnos del gate son globales. El default sigue siendo 2 en `umbrales.py` y
NO se cambia la constante: solo cambia de dónde se lee el valor efectivo.

Rojo sin el fix: con `gate_concurrencia = 3` en el config, `umbrales` y
`gate_cola._concurrencia()` hoy devuelven 2; con el fix devuelven 3. Sin
archivo vale 2; `"x"` o 0 avisan por stderr y valen 2. Se relee en cada
llamada, así que cambiar el config entre dos reclamos cambia el cupo sin
reiniciar el worker.

Unitario: HOME y `AGENT_RELAY_DIR` se redirigen a un temporal; sin procesos,
sin login y sin tocar el config real del dueño.
"""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import gate_cola  # noqa: E402
import umbrales  # noqa: E402


class GateConcurrenciaConfigTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.dir_cfg = base / ".agent-relay"
        self.dir_cfg.mkdir()
        self.config = self.dir_cfg / "config.toml"
        entorno = mock.patch.dict(
            os.environ,
            {"AGENT_RELAY_DIR": str(self.dir_cfg), "HOME": str(base)})
        entorno.start()
        self.addCleanup(entorno.stop)

    def escribir(self, texto):
        self.config.write_text(texto, encoding="utf-8")

    def test_config_tres_devuelve_tres(self):
        self.escribir("[topes]\ngate_concurrencia = 3\n")
        self.assertEqual(umbrales.gate_concurrencia_efectiva(), 3)
        self.assertEqual(gate_cola._concurrencia(), 3)
        self.assertEqual(gate_cola._concurrencia(), 3)

    def test_sin_archivo_devuelve_default(self):
        self.assertFalse(self.config.exists())
        self.assertEqual(umbrales.gate_concurrencia_efectiva(), 2)
        self.assertEqual(gate_cola._concurrencia(), 2)

    def test_clave_ausente_devuelve_default(self):
        self.escribir("[topes]\ncupo_maquina = 8\n")
        self.assertEqual(umbrales.gate_concurrencia_efectiva(), 2)

    def test_seccion_topes_ausente_devuelve_default(self):
        self.escribir("[roles.po]\nbuzon = \"PO\"\n")
        self.assertEqual(umbrales.gate_concurrencia_efectiva(), 2)

    def test_cadena_x_avisa_y_devuelve_default(self):
        self.escribir("[topes]\ngate_concurrencia = \"x\"\n")
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            valor = umbrales.gate_concurrencia_efectiva()
        self.assertEqual(valor, 2)
        self.assertIn("gate_concurrencia inválido", err.getvalue())
        self.assertIn("config.toml", err.getvalue())

    def test_cero_avisa_y_devuelve_default(self):
        self.escribir("[topes]\ngate_concurrencia = 0\n")
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            valor = umbrales.gate_concurrencia_efectiva()
        self.assertEqual(valor, 2)
        self.assertIn("gate_concurrencia inválido", err.getvalue())

    def test_toml_roto_avisa_y_devuelve_default(self):
        self.escribir("[topes\ngate_concurrencia = 3\n")
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            valor = umbrales.gate_concurrencia_efectiva()
        self.assertEqual(valor, 2)
        self.assertIn("config.toml ilegible", err.getvalue())

    def test_cambio_entre_reclamos_sin_reiniciar(self):
        self.escribir("[topes]\ngate_concurrencia = 3\n")
        self.assertEqual(gate_cola._concurrencia(), 3)
        self.escribir("[topes]\ngate_concurrencia = 2\n")
        self.assertEqual(gate_cola._concurrencia(), 2)
        self.escribir("[topes]\ngate_concurrencia = 4\n")
        self.assertEqual(gate_cola._concurrencia(), 4)

    def test_constante_no_se_cambia(self):
        """La enmienda del dueño: se lee de config, no se muta el default."""
        self.assertEqual(umbrales.gate_concurrencia, 2)


if __name__ == "__main__":
    unittest.main()
