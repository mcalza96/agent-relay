"""GATE-ENTREGA-OK-DESPIERTA: una entrega en verde se manda con clase `tecnico`.

Candado unitario, sin procesos reales: se observa la clase que `_avisar` le pasa
a `ruteo.enviar`. Sobre main el primer test falla por ASERCIÓN (recibe
`resultado`, modo `buzon-silencioso`), no por excepción ni error de import; los
otros dos fijan que la entrega en rojo y el merge en verde no cambian. M-2441:
con motor encendido el texto solo informa y la clase sigue siendo `resultado`.
"""
import os
import tempfile
import unittest
from unittest import mock

import gate.queue as gate_cola  # noqa: E402
from core import receipt_contract as contrato  # noqa: E402
import core.roles as roles  # noqa: E402
import messaging.routing as ruteo  # noqa: E402


class EntregaOkDespiertaTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = os.path.join(self.temp.name, "inbox")
        os.makedirs(self.root)

    def _clases(self, estado, tipo="entrega", **extra):
        pedido = {"id": "G-1", "tipo": tipo, "quien": "PM-x",
                  "ticket": "T-9", "sha": "a" * 40}
        pedido.update(extra)
        with mock.patch.object(ruteo, "enviar", return_value="M-1") as enviar, \
             mock.patch.object(gate_cola, "linea_estado", return_value="G-1 ok"), \
             mock.patch.object(roles, "po", return_value="PO"):
            gate_cola._avisar(self.root, pedido, estado, "a" * 40)
        return [c.args[1] for c in enviar.call_args_list], enviar

    def test_entrega_ok_envia_clase_tecnico_al_pm(self):
        clases, enviar = self._clases("ok")
        self.assertEqual(clases, ["tecnico"])
        self.assertEqual(enviar.call_args.kwargs.get("pm"), "PM-x")

    def test_entrega_rojo_sigue_en_resultado(self):
        clases, _ = self._clases("rojo")
        self.assertEqual(clases, ["resultado"])

    def test_merge_ok_al_pm_resultado_y_al_po_estado(self):
        clases, enviar = self._clases("ok", tipo="merge", pr=3, head="a" * 40)
        self.assertEqual(clases, ["resultado", "estado"])
        self.assertEqual([c.kwargs.get("pm") for c in enviar.call_args_list],
                         ["PM-x", None])

    def test_entrega_ok_con_motor_apagado_envia_tecnico(self):
        with mock.patch.object(contrato, "leer", return_value={"motor": False}) as consulta:
            clases, enviar = self._clases("ok", project="/proj")
        self.assertEqual(clases, ["tecnico"])
        self.assertEqual(enviar.call_args.kwargs.get("pm"), "PM-x")
        consulta.assert_called_once_with("/proj")

    def test_entrega_ok_con_motor_encendido_sigue_en_resultado(self):
        with mock.patch.object(contrato, "leer", return_value={"motor": True}) as consulta:
            clases, enviar = self._clases("ok", project="/proj")
        self.assertEqual(clases, ["resultado"])
        self.assertEqual(enviar.call_args.kwargs.get("pm"), "PM-x")
        consulta.assert_called_once_with("/proj")


if __name__ == "__main__":
    unittest.main()
