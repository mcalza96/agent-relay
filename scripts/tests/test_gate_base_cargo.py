#!/usr/bin/env python3
"""GATE-BASE-CARGO: la atribución de rojos de base cubre TODAS las fases del gate.

Rojo-sin-fix: con la plantilla `rojo` (solo Python) un nombre de cargo no deja
registro en la base, así que `relay-core::legacy` cuenta como nuevo y el merge
rechaza (G-2640 / intento 21:02 de #1031). El cambio corre el gate declarado
sobre la base —la misma lista de fases que la F— y lee todos sus JUnit: el rojo
se reconoce como heredado sin mirar qué lenguaje lo originó.

Dobles en memoria: ni git, ni subprocess, ni suite.
"""
from __future__ import annotations

import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import gate.runner as dw_gate  # noqa: E402

BASE = "b" * 40
FALLOS = ["relay-core::legacy > desconocido_da_error_y_no_default",
          "relay-core::legacy > cubre_todos_los_status_y_sufijos"]
NOMBRES = [dw_gate._nombre(t) for t in FALLOS]
ROJO_PY = "python3 adapters/gate/python_unittest.py rojo {tests}"


class AtribucionTodasLasFases(unittest.TestCase):
    def resumen(self, nombres: list) -> dict:
        return {"tests": 4, "fallos": len(nombres), "fallidos": len(nombres),
                "errores": 0, "saltados": 0, "flaky": 0, "lentos": [],
                "nombres": list(nombres), "errores_mensajes": []}

    def heredados(self, nombres_base: list | None):
        exc = dw_gate.GateRojo(
            "gate rechazado (100); se conserva el worktree; tests fallidos: "
            + ", ".join(FALLOS), FALLOS)
        resumen = self.resumen(nombres_base) if nombres_base is not None else None
        vistos = []

        def verificar(project, tip, **kwargs):
            vistos.append((project, tip, kwargs))
            return 100, (resumen, []), "nextest: 2 fallos"

        # Vía vieja: la plantilla `rojo` no genera JUnit para un nombre de cargo.
        with mock.patch.object(dw_gate._contrato, "rojo", return_value=ROJO_PY), \
             mock.patch.object(dw_gate, "selectores",
                               return_value=["scripts/tests/relay-core::legacy/x.py"]), \
             mock.patch.object(dw_gate, "_correr_en_temporal",
                               side_effect=lambda *a, **k: (1, "sin modulo", (None, []))), \
             mock.patch.object(dw_gate, "_commit", side_effect=lambda _p, sha: sha), \
             mock.patch.object(dw_gate, "_verificar_gate", side_effect=verificar):
            resultado = dw_gate.rojos_heredados("/app", BASE, exc)
        self.vistos = vistos
        return resultado

    def test_rojo_de_cargo_heredado_pasa(self):
        """Rojo-sin-fix: sin el cambio la atribución Python-only da None."""
        self.assertEqual(self.heredados(FALLOS), NOMBRES)
        self.assertEqual(self.vistos, [("/app", BASE, {"etapa": "mergear"})])

    def test_un_rojo_nuevo_sigue_rechazando(self):
        self.assertIsNone(self.heredados(["relay-core::otro > falla"]))

    def test_sin_resultados_en_la_base_sigue_rechazando(self):
        self.assertIsNone(self.heredados(None))


if __name__ == "__main__":
    unittest.main()
