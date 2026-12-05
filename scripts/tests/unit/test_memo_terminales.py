"""PANEL-CPU: el panel recuerda los pedidos terminales entre refrescos.

Dueño 2026-12-02 («la cpu sigue sufriendo»): el panel recalculaba la vida de
~750 pedidos cada 2 s. Con `MEMO_TERMINALES` activo, un `terminal` no se
recalcula mientras sus archivos en `.lanzar/` no cambien; si cambian, sí.
Apagado (None, el motor y el fondo) todo se calcula como antes.
"""
import os
import tempfile
import unittest
from unittest import mock

from core import records


class MemoTerminalesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        os.makedirs(os.path.join(self.root, records.LANZAR_DIR))
        self.entry = {"id": "T-1--PM--1", "ticket": "T-1"}
        self.addCleanup(self.tmp.cleanup)
        self.addCleanup(setattr, records, "MEMO_TERMINALES", records.MEMO_TERMINALES)

    def contar(self, vida):
        """Dobla la máquina del motor; devuelve el mock que cuenta los cálculos."""
        from messaging import store as motor
        self.enterContext(mock.patch.object(motor, "vivo", return_value=vida == "vivo"))
        return mock.patch.object(motor, "estado_recibo", return_value="x")

    def test_terminal_no_se_recalcula_hasta_que_cambia_un_archivo(self):
        records.MEMO_TERMINALES = {}
        with self.contar("terminal") as calculo:
            self.assertEqual(records.estado_pedido(self.entry, self.root), "terminal")
            self.assertEqual(records.estado_pedido(self.entry, self.root), "terminal")
            self.assertEqual(calculo.call_count, 1)
            ruta = os.path.join(self.root, records.LANZAR_DIR, "T-1--PM--1.json.blocked")
            with open(ruta, "w") as f:
                f.write("{}")
            records.estado_pedido(self.entry, self.root)
            self.assertEqual(calculo.call_count, 2)

    def test_vivo_y_apagado_siempre_se_calculan(self):
        records.MEMO_TERMINALES = {}
        with self.contar("vivo") as calculo:
            records.estado_pedido(self.entry, self.root)
            records.estado_pedido(self.entry, self.root)
            self.assertEqual(calculo.call_count, 2)
        records.MEMO_TERMINALES = None
        with self.contar("terminal") as calculo:
            records.estado_pedido(self.entry, self.root)
            records.estado_pedido(self.entry, self.root)
            self.assertEqual(calculo.call_count, 2)


if __name__ == "__main__":
    unittest.main()
