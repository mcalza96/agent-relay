"""GATE-SIN-RECHAZO-POR-CARGA: a `tope` is infrastructure, never a verdict.

Doubles at the queue_exec seams: no suite, no git, no relay binary.
"""
import unittest
from unittest import mock

import gate.queue as gate_cola
import gate.queue_exec as queue_exec
from gate import runner as dw_gate
from worktree import base_red, delivery as dw_entrega

TOPE = dw_gate.TopeExcedido("gate excedio el tope de 900 s; probable test colgado")


class TopeEsInfraTest(unittest.TestCase):
    def test_merge_tope_is_interrupted_without_notice(self):
        pedido = dict(id="G-1", tipo="merge", pr=7, head="a" * 40, root="/x/inbox")
        with mock.patch.object(gate_cola, "continuar_merge", side_effect=TOPE), \
             mock.patch.object(gate_cola, "_avisar") as avisar:
            estado, detalle = queue_exec.ejecutar_merge(pedido)
        self.assertEqual(estado, "interrumpido")
        self.assertIn("sin-resultados", detalle)
        avisar.assert_not_called()
        self.assertNotIn("_avisado", pedido)

    def test_entrega_tope_is_interrupted_and_not_returned_to_the_dev(self):
        pedido = dict(id="G-2", tipo="entrega", project="/x/app", sha="b" * 40,
                      root="/x/inbox", request_id="T--PM--1")
        with mock.patch.object(dw_entrega, "pedido_vivo", return_value={}), \
             mock.patch.object(dw_gate, "_destino_entrega", return_value="/x/d"), \
             mock.patch.object(dw_gate, "_gate_entrega", side_effect=TOPE), \
             mock.patch.object(base_red, "veredicto_rojo") as rojo:
            estado, detalle = queue_exec._ejecutar_entrega(pedido)
        self.assertEqual(estado, "interrumpido")
        self.assertIn("tope", detalle)
        rojo.assert_not_called()


if __name__ == "__main__":
    unittest.main()
