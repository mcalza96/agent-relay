"""VIGIA-NO-ESCALA: el [bloqueo] del vigía con ack no escala al dueño (M-6296).

Candado de regresión para la excepción a solo-rust (M-2828): `vigia` debe ser
remitente de sistema, igual que `vigilante` o `check`. Sin el fix, `exigente`
trata el [bloqueo] como si lo escribiera una persona: el ack no lo cierra y
`escala` lo termina mandando al dueño. El aviso se genera con `reloj_parado`
(y su dedup real), con despertar doblado, reloj simulado, sin red ni git.
"""

import datetime
import json
import os
import tempfile
import unittest
from unittest import mock

import messaging.mailbox as inbox  # noqa: E402
import messaging.to_owner as al_dueno  # noqa: E402
from messaging import vigil_alarms  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 19, 12, 0, tzinfo=TZ)
T0 = "2026-11-19 10:00 -0300"
T61 = "2026-11-19 10:59 -0300"


class VigiaNoEscalaTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.root = os.path.join(temporal.name, "inbox")
        os.makedirs(self.root)
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w", encoding="utf-8") as f:
            json.dump({"corte_arranque": "2026-11-19 00:00 -0300"}, f)
        suelto = mock.patch.object(inbox.proyectos, "suelto")
        self.suelto = suelto.start()
        self.addCleanup(suelto.stop)
        self.corte = datetime.datetime.strptime("2026-11-19 00:00 -0300", inbox.FMT)

    def alarma_ackeada(self):
        """El [bloqueo] real de `reloj_parado`, sellado a T61 y ackeado al minuto."""
        marca = datetime.datetime.strptime(T61, inbox.FMT).timestamp()
        with mock.patch("messaging.store.now", return_value=T61):
            vigil_alarms.reloj_parado(self.root, marca)
        mensajes = inbox.messages(self.root, "PO")
        self.assertEqual(len(mensajes), 1)
        mensaje = mensajes[0]
        self.assertEqual(mensaje.sender, "vigia")
        inbox.ack(self.root, "PO", [mensaje.id], when=T0, actor="PO")
        return mensaje

    def escaladas(self):
        """Todo aviso de escala del check, en el buzón que llegue."""
        return [(pm, m) for pm in inbox.mailboxes(self.root)
                for m in inbox.messages(self.root, pm)
                if m.sender == "check" and ("obligación vencida" in m.text
                                            or "escalar a" in m.text)]

    def test_bloqueo_del_vigia_ack_no_queda_pendiente(self):
        mensaje = self.alarma_ackeada()
        self.suelto.assert_any_call("despertar", self.root, "PO")  # la alarma sí avisa
        pendientes = [(pm, m.id) for pm, m in
                      inbox._decisiones_pendientes(self.root, self.corte)]
        self.assertNotIn(("PO", mensaje.id), pendientes)

    def test_bloqueo_del_vigia_ack_no_escala_al_dueno(self):
        mensaje = self.alarma_ackeada()
        lineas, _flags = inbox.diagnostico(self.root, today=HOY)
        self.assertFalse([l for l in lineas if "pendiente:" in l and mensaje.id in l],
                         lineas)
        self.assertEqual(self.escaladas(), [])


if __name__ == "__main__":
    unittest.main()
