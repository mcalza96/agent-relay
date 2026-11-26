#!/usr/bin/env python3
"""GATE-PEDIDO-VIVO: una entrega de un pedido que ya no existe no gasta la suite.

G-597 (TICKET-PREVIO) corrió 3 min a las 05:42 sobre un pedido descartado a las
05:36; G-629 (LINEA-PEDIDOS-VIVOS) corrió a las 10:28 sobre uno cerrado a las
10:07. Ambos fallaron recién al escribir el recibo: «metadata no coincide».
Unitario: el gate y la validación son dobles.
"""
import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import gate_cola  # noqa: E402
from dw import entrega as dw_entrega  # noqa: E402
from dw import gate as dw_gate  # noqa: E402

PEDIDO = {"tipo": "entrega", "project": "/no/existe", "sha": "a" * 40,
          "root": "/no/existe/inbox", "request_id": "T--PM-x--20261126000000-1"}


class GatePedidoVivoTest(unittest.TestCase):
    def test_pedido_que_ya_no_existe_no_corre_la_suite(self):
        """Rojo sin el fix: la suite corría y el error llegaba al final."""
        with (mock.patch.object(dw_entrega, "pedido_vivo",
                                side_effect=ValueError("pedido sin lanzamiento único registrado")),
              mock.patch.object(dw_gate, "_gate_registro") as suite,
              mock.patch.object(dw_entrega, "completar") as completar):
            estado, detalle = gate_cola._ejecutar(dict(PEDIDO))
        self.assertEqual(estado, "error")
        self.assertIn("pedido sin lanzamiento", detalle)
        suite.assert_not_called()
        completar.assert_not_called()

    def test_pedido_vivo_corre_la_suite_y_completa(self):
        with (mock.patch.object(dw_entrega, "pedido_vivo", return_value={}),
              mock.patch.object(dw_gate, "con_main", side_effect=lambda p, sha: sha),
              mock.patch.object(dw_gate, "_gate_registro") as suite,
              mock.patch.object(dw_entrega, "completar") as completar):
            self.assertEqual(gate_cola._ejecutar(dict(PEDIDO)), ("ok", ""))
        suite.assert_called_once()
        completar.assert_called_once()


if __name__ == "__main__":
    unittest.main()
