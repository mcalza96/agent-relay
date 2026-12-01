"""DECISION-ASISTENTE-CIERRA: la [decisión-dueño] que escribe el asistente a un
PM transmite una decisión tomada; el ack la cierra y no vuelve escalada a su
autor. La de un PM (o de un PO distinto del asistente) sigue exigiendo cita.
"""

import datetime
import json
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import messaging.to_owner as al_dueno  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 19, 12, 0, tzinfo=TZ)
T0 = "2026-11-19 10:00 -0300"
CORTE = datetime.datetime(2026, 11, 19, 0, 0, tzinfo=TZ)


class DecisionAsistenteCierraTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w", encoding="utf-8") as f:
            json.dump({"corte_arranque": "2026-11-19 00:00 -0300"}, f)
        self.asis = al_dueno.asistente(self.root)

    def tearDown(self):
        self.tmp.cleanup()

    def pendientes(self):
        return {(pm, m.id, m.sender) for pm, m in inbox._decisiones_pendientes(self.root, CORTE)}

    def test_decision_del_asistente_ackeada_no_es_pendiente(self):
        mid = inbox.send(self.root, "PM-a", self.asis, "[decisión-dueño] opción A, aplícala", T0)
        inbox.ack(self.root, "PM-a", [mid])
        self.assertNotIn(("PM-a", mid, self.asis), self.pendientes())

    def test_decision_pedida_por_un_pm_sigue_pendiente(self):
        mid = inbox.send(self.root, self.asis, "PM-a", "[decisión-dueño] ¿subo el cupo?", T0)
        inbox.ack(self.root, self.asis, [mid])
        self.assertIn((self.asis, mid, "PM-a"), self.pendientes())

    def test_bloqueo_del_asistente_sigue_exigiendo(self):
        m = inbox.Message("M-9", self.asis, T0, "[bloqueo] falta tu diagnóstico", "2026-11-19 10:05 -0300")
        self.assertEqual(al_dueno.exige(self.root, m), "bloqueo")


if __name__ == "__main__":
    unittest.main()
