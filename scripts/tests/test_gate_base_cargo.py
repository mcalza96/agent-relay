#!/usr/bin/env python3
"""GATE-BASE-CARGO (R4): mergear acepta los rojos de cargo que main ya tiene.

Criterio: todo rojo heredado pasa para CUALQUIER fase del gate, sin caso
especial para cargo; un rojo nuevo sigue rechazando. La comparación es
agnóstica al lenguaje: la fila completa une todos los JUnit, así un rojo de
`relay-core::legacy` cuenta igual que uno de Python. Dobles en memoria: ni
git, ni subprocesos, ni la gestión real.
"""
from __future__ import annotations

import unittest
from unittest import mock

from gate import runner as dw_gate

BASE = "b" * 40
TIP = "c" * 40
ARBOL = "d" * 40
LEGACY = ["relay-core::legacy > desconocido_da_error_y_no_default",
          "relay-core::legacy > cubre_todos_los_status_y_sufijos"]
NUEVO = "unit.x.test_y.Caso > test_z"


def _fila(fallos):
    return {"tree": ARBOL, "modo": "completa", "resultado": "rojo", "fallos": list(fallos)}


class AtribucionTodasLasFases(unittest.TestCase):
    """`fallan_en_base` no pasa por la plantilla `rojo` (Python-only)."""

    def setUp(self):
        self.tienda = []
        self.llamadas = []
        registro = list(LEGACY)

        def gate(project, sha, **kw):
            self.llamadas.append(kw)
            self.tienda.append(_fila(registro))
            raise dw_gate.GateRojo("gate rechazado (100); tests fallidos: "
                                   + ", ".join(registro), list(registro))

        parches = [
            mock.patch.object(dw_gate, "_commit", return_value=TIP),
            mock.patch.object(dw_gate, "git", side_effect=lambda p, *a: ARBOL),
            mock.patch.object(dw_gate, "_filas_gate", side_effect=lambda p: list(self.tienda)),
            mock.patch.object(dw_gate, "gate", side_effect=gate),
            # Sin plantilla Python-only: la atribución igual funciona (agnóstica).
            mock.patch.object(dw_gate._contrato, "rojo", return_value=None),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def _heredados(self, fallos):
        exc = dw_gate.GateRojo("gate rechazado (100); tests fallidos: " + ", ".join(fallos[:3]),
                               list(fallos))
        return dw_gate.rojos_heredados("/app", BASE, exc)

    def test_rojo_de_cargo_heredado_pasa(self):
        self.assertEqual(self._heredados(LEGACY), [t.replace(" > ", ".") for t in LEGACY])
        self.assertEqual(self.llamadas[0].get("etapa"), "mergear")

    def test_rojo_nuevo_sigue_rechazando(self):
        self.assertIsNone(self._heredados(LEGACY + [NUEVO]))

    def test_reutiliza_la_fila_sin_correr(self):
        self.tienda.append(_fila(LEGACY))
        with mock.patch.object(dw_gate, "gate", side_effect=AssertionError("la fila basta")):
            self.assertEqual(self._heredados(LEGACY), [t.replace(" > ", ".") for t in LEGACY])
        self.assertEqual(self.llamadas, [])


if __name__ == "__main__":
    unittest.main()
