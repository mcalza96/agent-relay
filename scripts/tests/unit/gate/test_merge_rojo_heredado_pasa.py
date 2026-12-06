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
        self.assertIn("gate_heredando(", inspect.getsource(dw_cierre._puerta_por_defecto))


class HeredadosSobreLaListaCompleta(unittest.TestCase):
    """El aviso cita tres; la atribución revisa TODOS los rojos de la corrida."""

    FALLOS = [f"unit.m.test_{i}.Caso > test_{i}" for i in range(5)]

    def _heredados(self, en_base):
        exc = dw_gate.GateRojo("gate rechazado (1); tests fallidos: "
                               + ", ".join(self.FALLOS[:3]), self.FALLOS)
        with mock.patch.object(dw_gate, "fallan_en_base", return_value=en_base) as corrida:
            resultado = dw_gate.rojos_heredados("/app", BASE, exc)
        self.pedidos = corrida.call_args.args[2] if corrida.call_args else None
        return resultado

    def test_rojo_nuevo_fuera_de_los_tres_citados_rechaza(self):
        base = {t.replace(" > ", ".") for t in self.FALLOS[:4]}  # el quinto pasa en base
        self.assertIsNone(self._heredados(base))
        self.assertEqual(len(self.pedidos), 5)

    def test_todos_en_base_con_nombres_junit_son_heredados(self):
        base = {t.replace(" > ", ".") for t in self.FALLOS}
        self.assertEqual(len(self._heredados(base)), 5)

    def test_base_sin_paquete_y_con_subtest_es_el_mismo_test(self):
        """El runner acotado nombra `test_x.Clase.t` y `t (param)`: calza igual."""
        base = {"test_0.Caso.test_0 (comando='x')"} | {
            t.replace(" > ", ".").split(".", 2)[2] for t in self.FALLOS[1:]}
        self.assertEqual(len(self._heredados(base)), 5)

    def test_corrida_sin_resultados_rechaza(self):
        self.assertIsNone(self._heredados(None))


if __name__ == "__main__":
    unittest.main()
