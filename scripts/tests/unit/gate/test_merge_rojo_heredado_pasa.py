#!/usr/bin/env python3
"""MERGE-ROJO-DE-BASE (dueño 2026-12-02): `mergear` acepta los rojos que ya fallan en main.

Criterio 1: la F roja cuyos tests rojos fallan todos igual en su base pasa.
Criterio 2: un rojo nuevo (o no concluyente) sigue rechazando con el error del gate.
Criterio 3: el tope excedido se propaga sin atribuir.
Criterio 4: la puerta por defecto de `mergear_cadena` es `gate_heredando`.
"""
from __future__ import annotations

import inspect
import unittest
from unittest import mock

from gate import runner as dw_gate
from worktree import close as dw_cierre

F = "f" * 40
BASE = "b" * 40
ROJO = ValueError("gate rechazado (1); tests fallidos: unit.x.test_y.Caso > test_z")


class GateHeredando(unittest.TestCase):
    def _puerta(self, heredados, efecto=ROJO):
        with mock.patch.object(dw_gate, "gate", side_effect=efecto) as gate, \
             mock.patch.object(dw_gate, "rojos_heredados", return_value=heredados) as atribuir:
            try:
                return dw_gate.gate_heredando(dw_gate.gate, "/app", F, BASE, ticket="T-1", pr=7, etapa="mergear")
            finally:
                self.gate, self.atribuir = gate, atribuir

    def test_rojo_heredado_de_la_base_pasa(self):
        self.assertIsNone(self._puerta(["unit.x.test_y.Caso > test_z"]))
        self.assertEqual(self.gate.call_args.kwargs["gate_base"], BASE)
        self.assertEqual(self.atribuir.call_args.args[:2], ("/app", BASE))

    def test_rojo_nuevo_sigue_rechazando(self):
        with self.assertRaisesRegex(ValueError, "gate rechazado"):
            self._puerta(None)

    def test_tope_excedido_no_se_atribuye(self):
        with self.assertRaises(dw_gate.TopeExcedido):
            self._puerta(["x"], efecto=dw_gate.TopeExcedido("tope"))
        self.atribuir.assert_not_called()

    def test_la_puerta_de_mergear_es_gate_heredando(self):
        self.assertIn("gate_heredando(", inspect.getsource(dw_cierre.mergear_cadena))


if __name__ == "__main__":
    unittest.main()
