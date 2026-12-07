"""AVISO-SE-REPITE: el error de lanzamiento avisa con la clase y las salidas correctas.

Todo con dobles de `ruteo.enviar`: nadie duerme, nadie lanza procesos y ningún
buzón real se toca. El recordatorio y el escalamiento de la excepción del motor
viven en Rust (RUST-65): `motor_reglas.rs::seguimiento_recuerda_al_pm_y_luego_escala_al_po`.
"""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import messaging.routing as ruteo
from worktree import state as nucleo  # noqa: E402
from launcher import launch as lanzar

PID = "AVISO-SE-REPITE--PM-x--001"


class AvisoSeRepiteTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.entry = {"id": PID, "pm": "PM-x", "ticket": "AVISO-SE-REPITE",
                      "project": str(base / "proj"), "linea": "L",
                      "prompt": str(base / "prompt.md")}
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        self.enviados = []
        patch.object(ruteo, "enviar", side_effect=self._capturar).start()

    def _capturar(self, root, clase, remitente, texto, **kw):
        self.enviados.append((clase, remitente, texto, kw))

    def test_4_blocked_de_preparacion_es_encargo_tecnico(self):
        lanzar._notify_launch_error(self.root, dict(self.entry, status="blocked"),
                                    "preparación rechazada antes del CLI: boom.")
        self.assertEqual(len(self.enviados), 1)
        cls, _remitente, texto, kw = self.enviados[0]
        self.assertEqual(cls, "tecnico")
        self.assertTrue(texto.startswith("[encargo]"))
        self.assertIn("--retry", texto)
        self.assertIn("descartar", texto)
        self.assertEqual(kw["pm"], "PM-x")

    def test_5_inicio_incierto_sigue_siendo_bloqueo(self):
        lanzar._notify_launch_error(self.root, dict(self.entry, status="uncertain"),
                                    "inicio incierto, no reintentar automáticamente: boom")
        self.assertEqual(len(self.enviados), 1)
        cls, _remitente, texto, _kw = self.enviados[0]
        self.assertEqual(cls, "resultado")
        self.assertTrue(texto.startswith("[bloqueo]"))
        self.assertNotIn("--retry", texto)


if __name__ == "__main__":
    unittest.main()
