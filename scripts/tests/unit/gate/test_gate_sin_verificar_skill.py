"""GATE-SIN-VERIFICAR-SKILL: el hijo del gate no pasa por la puerta de la skill.

El drenador lanza `relay gate_cola ejecutar <gestion> <id>` con la instantánea
de la skill vigente; pasar por `skill_al_dia.verificar` lo dejaba sin veredicto
cuando la skill estaba sucia. Dobles de `verificar`, del registro y del módulo
delegado: sin git, sin red, sin skill real y sin subprocesos. Los dos tests
fallan en la base con aserción (rc / existencia de la exención), nunca con
error de import ni de red.
"""
import contextlib
import importlib
import io
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import cli.relay as relay  # noqa: E402

RECHAZO = "skill atrasada en 3 commits y no se puede avanzar: cambios locales"


class GateSinVerificarSkillTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = Path(temporal.name)
        self.veredicto = self.gestion / "veredicto.txt"
        self.vistos_verificar = []
        self.acciones = []

        delegado = mock.Mock()

        def main(argv):
            self.acciones.append(list(argv))
            self.veredicto.write_text("veredicto: " + " ".join(argv),
                                      encoding="utf-8")
            return 0

        delegado.main.side_effect = main
        self.delegado = delegado

        self.original_verificar = relay.skill_al_dia.verificar
        self.original_exigir = relay.exigir_registro
        self.original_importar = importlib.import_module

        def verificar(*args, **kwargs):
            self.vistos_verificar.append((args, kwargs))
            return RECHAZO

        def importar(nombre, *args, **kwargs):
            if nombre in ("gate_cola", "gate.queue"):
                return self.delegado
            return self.original_importar(nombre, *args, **kwargs)

        relay.skill_al_dia.verificar = verificar
        relay.exigir_registro = lambda *a, **k: None
        importlib.import_module = importar
        self.addCleanup(self._restaurar)

    def _restaurar(self):
        relay.skill_al_dia.verificar = self.original_verificar
        relay.exigir_registro = self.original_exigir
        importlib.import_module = self.original_importar

    def ejecutar(self, argv):
        error = io.StringIO()
        with mock.patch.object(os, "getcwd", return_value=str(self.gestion)), \
             contextlib.redirect_stderr(error):
            rc = relay.main(list(argv))
        return rc, error.getvalue()

    def test_hijo_corre_y_deja_veredicto_con_la_skill_sucia(self):
        rc, error = self.ejecutar(["gate_cola", "ejecutar", str(self.gestion), "G-1"])

        self.assertEqual(rc, 0, "el hijo debe correr aunque verificar rechace: " + error)
        self.assertEqual(self.vistos_verificar, [], "el hijo no pasa por verificar")
        self.assertEqual(self.acciones, [["ejecutar", str(self.gestion), "G-1"]])
        self.assertIn("veredicto: ejecutar", self.veredicto.read_text(encoding="utf-8"))

    def test_el_bypass_esta_acotado_y_el_resto_sigue_bloqueado(self):
        exento = getattr(relay, "_sin_puerta_skill", None)
        self.assertIsNotNone(exento, "relay debe declarar la exención del hijo")
        self.assertTrue(exento(["gate_cola", "ejecutar", "g", "G-1"]))
        for argv in (["gate_cola", "avanzar", "g"],
                     ["gate_cola", "estado", "g", "G-1"],
                     ["dream", "ejecutar", "g", "G-1"],
                     ["gate_cola"]):
            with self.subTest(argv=argv):
                self.assertFalse(exento(argv))

        for argv in (["dream", "umbrales", str(self.gestion)],
                     ["gate_cola", "avanzar", str(self.gestion)],
                     ["gate_cola", "estado", str(self.gestion), "G-1"]):
            with self.subTest(argv=argv):
                rc, error = self.ejecutar(argv)
                self.assertEqual(rc, 1, "la puerta sigue para " + repr(argv) + ": " + error)
                self.assertIn(RECHAZO, error)

        self.assertEqual(len(self.vistos_verificar), 3)
        self.assertEqual(self.acciones, [], "ninguna acción se delegó sin veredicto")
        self.assertFalse(self.veredicto.exists(), "sin ejecución no hay veredicto")


if __name__ == "__main__":
    unittest.main()
