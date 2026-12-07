"""MOTOR-ENCENDER: el gate verde de entrega no pide «integra» si el motor lo hace.

Cinco candados (rojos sin el fix): con motor el aviso no pide integrar, sin motor
sigue igual, el rojo no cambia, agent-relay trae la clave y `gate_cola` no relee
el toml. Todo con dobles de `contrato.leer` e `inbox.send`.
"""
import sys
import unittest
from pathlib import Path
from unittest import mock

RAIZ = Path(__file__).resolve().parents[3]

import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import gate.gate_status as gate_estado  # noqa: E402
from core import receipt_contract as contrato  # noqa: E402

SHA = "a" * 40
ID = "G-1"


class MotorEncenderTest(unittest.TestCase):
    def setUp(self):
        self.pedido = {"id": ID, "quien": "PM-x", "tipo": "entrega", "project": "/proj"}

    def _avisar(self, estado="ok", *, encendido):
        with mock.patch.object(contrato, "leer", return_value={"motor": encendido}) as consulta, \
                mock.patch.object(inbox, "send", return_value="M-1") as enviar:
            gate_cola._avisar("/r", dict(self.pedido), estado, SHA)
        # La marca de clase es metadato de ruteo, no parte del texto del gate.
        return enviar.call_args.args[3].removesuffix(" {clase:tecnico}"), consulta

    # 1. Con motor el aviso no pide integrar; una sola consulta al motor.
    def test_con_motor_el_aviso_no_pide_integrar(self):
        texto, consulta = self._avisar(encendido=True)
        self.assertNotIn("integra y lanza", texto)
        self.assertIn(f"entrega sobre {SHA[:12]}: verde; el motor integra", texto)
        consulta.assert_called_once_with("/proj")

    # 2. Sin motor el texto queda como hoy; la clase pasa a tecnico y el helper la quita.
    def test_sin_motor_el_aviso_sigue_igual(self):
        texto, consulta = self._avisar(encendido=False)
        self.assertEqual(
            texto,
            f"[encargo] gate {ID} ok: entrega sobre {SHA[:12]}: integra y lanza el siguiente")
        consulta.assert_called_once_with("/proj")

    # 3. El gate rojo no cambia ni consulta al motor.
    def test_rojo_no_cambia(self):
        texto, consulta = self._avisar("rojo", encendido=True)
        self.assertEqual(texto, f"[encargo] gate {ID} rojo: entrega sobre {SHA[:12]} {{clase:resultado}}")
        self.assertNotIn("integra", texto)
        consulta.assert_not_called()

    # 4. La raíz del repo trae la clave: `contrato.leer`, sin releer desde el gate.
    def test_agent_relay_tiene_el_motor_encendido(self):
        raiz = str(Path(__file__).resolve().parents[4])
        self.assertIs(contrato.leer(raiz).get("motor"), True)
        self.assertTrue(gate_estado.motor_integra({"project": raiz}))

    # 5. `gate_cola` no conoce el archivo ni al lector del contrato.
    def test_gate_cola_no_lee_el_toml(self):
        fuente = (RAIZ / "gate/queue.py").read_text(encoding="utf-8")
        self.assertNotIn("proyecto.toml", fuente)
        self.assertNotIn("contrato.leer", fuente)
        estado = (RAIZ / "gate/gate_status.py").read_text(encoding="utf-8")
        self.assertIn("def motor_integra", estado)  # el sufijo de la línea lo decide `gate_estado`


if __name__ == "__main__":
    unittest.main()
