#!/usr/bin/env python3
"""ENTREGA-ROJO-DE-BASE en la vía real: el gate encolado y la atribución con ERROR.

Criterio 1: `gate.queue._ejecutar_entrega` con todo el rojo heredado de la base
da "ok", escribe el recibo con `rojo_base` y nombra los heredados.
Criterio 2: con un rojo nuevo sigue "rojo" y sin recibo.
Criterio 3: `atribuir_rojo` cuenta como `main-rojo` un test que corrió y dio
ERROR en la base (el JUnit lo nombra); un ERROR que no nombra al test (no cargó) no concluye.
"""
from __future__ import annotations

import unittest
from unittest import mock

from gate import queue as gate_cola
from gate import runner as dw_gate
from worktree import delivery as dw_entrega

SHA = "a" * 40
BASE = "b" * 40
TEST = "unit.x.test_y.Caso > test_z"
ENTRY = {"id": "T-1--PM-x--1", "project": "/app", "base": BASE, "directory": "/wt"}
PEDIDO = {"project": "/app", "sha": SHA, "root": "/g/inbox", "request_id": "T-1--PM-x--1",
          "ticket": "T-1", "clase": "mejora"}


class EjecutarEntregaHereda(unittest.TestCase):
    def setUp(self):
        self.recibos = []
        for objetivo, nombre, valor in (
                (dw_entrega, "pedido_vivo", mock.Mock(return_value=ENTRY)),
                (dw_gate, "_destino_entrega", mock.Mock(return_value="origin/main")),
                (dw_gate, "_gate_entrega", mock.Mock(side_effect=ValueError(
                    f"gate rechazado (1); tests fallidos: {TEST}"))),
                (dw_entrega, "completar", mock.Mock(side_effect=lambda r, i, s: self.recibos.append(("completar", s)))),
                (dw_entrega, "proyectar_recibo", mock.Mock(side_effect=lambda r, i, **d: dict(d)))):
            parche = mock.patch.object(objetivo, nombre, valor)
            parche.start()
            self.addCleanup(parche.stop)

    def test_rojo_heredado_entrega_con_recibo(self):
        with mock.patch.object(dw_gate, "rojos_heredados", return_value=[TEST]) as heredados:
            estado, causa = gate_cola._ejecutar_entrega(dict(PEDIDO))
        self.assertEqual(estado, "ok")
        self.assertIn(TEST, causa)
        self.assertEqual(self.recibos, [("completar", SHA)])
        self.assertEqual(heredados.call_args.args[1], BASE)

    def test_rojo_nuevo_sigue_rechazando_sin_recibo(self):
        with mock.patch.object(dw_gate, "rojos_heredados", return_value=None):
            estado, causa = gate_cola._ejecutar_entrega(dict(PEDIDO))
        self.assertEqual(estado, "rojo")
        self.assertIn("no se escribe el recibo", causa)
        self.assertEqual(self.recibos, [])


class AtribuirConError(unittest.TestCase):
    def _atribuir(self, resumen, codigo=1):
        with mock.patch.object(dw_gate._contrato, "rojo", return_value="python3 -m unittest {tests}"), \
             mock.patch.object(dw_gate, "selectores", side_effect=lambda p, t: list(t)), \
             mock.patch.object(dw_gate, "_commit", return_value=BASE), \
             mock.patch.object(dw_gate, "_correr_en_temporal", return_value=(codigo, "", (resumen, []))):
            return dw_gate.atribuir_rojo("/app", BASE, [TEST])

    def test_error_del_test_en_la_base_es_main_rojo(self):
        veredicto, _ = self._atribuir({"tests": 1, "fallidos": 0, "errores": 1, "nombres": [TEST]})
        self.assertEqual(veredicto, "main-rojo")

    def test_test_que_no_carga_en_la_base_no_concluye(self):
        veredicto, _ = self._atribuir({"tests": 1, "fallidos": 0, "errores": 1,
                                       "nombres": ["otro.modulo > carga"]})
        self.assertEqual(veredicto, "no-concluyente")


if __name__ == "__main__":
    unittest.main()
