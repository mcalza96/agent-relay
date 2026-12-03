"""EXIGENTE-IDENTIDAD: un [bloqueo] solo exige si lo firma una identidad que responde (M-6317).

Candado de regresión de la misma clase que VIGIA-NO-ESCALA (M-2850): el aviso de
`skill_sync._avisar_bloqueo` firma `relay` y, al no estar en `store.SISTEMA`,
`to_owner.exigente` lo trataba como si lo escribiera una persona: con ack o ya
resuelto seguía en `_decisiones_pendientes` y `escala` lo mandaba al dueño como
«obligación vencida». El arreglo es el predicado de identidad en `to_owner`,
NO agregar remitentes a `SISTEMA`. Buzones reales en un TemporaryDirectory,
despertar doblado, reloj simulado: sin red, sin git y sin login.
"""
import datetime
import json
import os
import tempfile
import unittest
from unittest import mock

import messaging.mailbox as inbox  # noqa: E402
import messaging.to_owner as al_dueno  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 12, 3, 12, 0, tzinfo=TZ)
CORTE = "2026-12-03 00:00 -0300"
VIEJO = "2026-12-03 10:00 -0300"  # 120 min > dp_po_tecnica_min (60)
HEAD = "| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n"


class ExigenteIdentidadTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="exigente-identidad-")
        self.addCleanup(temporal.cleanup)
        self.root = os.path.join(temporal.name, "inbox")
        os.makedirs(self.root)
        for buzon in ("PO", "claude", "PM-ejecutable", "PM-urgencias"):
            with open(os.path.join(self.root, f"{buzon}.md"), "w", encoding="utf-8") as f:
                f.write(f"[Inbox {buzon}]\n\n{HEAD}")
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w", encoding="utf-8") as f:
            json.dump({"corte_arranque": CORTE}, f)
        suelto = mock.patch.object(inbox.proyectos, "suelto")
        self.suelto = suelto.start()
        self.addCleanup(suelto.stop)
        self.corte = datetime.datetime.strptime(CORTE, inbox.FMT)

    def pendientes(self):
        return [(pm, m.id, m.sender) for pm, m in
                inbox._decisiones_pendientes(self.root, self.corte)]

    def escaladas(self):
        """Todo aviso de escala del check, en el buzón que llegue."""
        return [(pm, m) for pm in inbox.mailboxes(self.root)
                for m in inbox.messages(self.root, pm)
                if m.sender == "check" and ("obligación vencida" in m.text
                                            or "escalar a" in m.text)]

    def test_bloqueo_de_relay_ack_no_queda_pendiente(self):
        """M-6317: el aviso de skill firma `relay`; con ack no exige salida."""
        mid = inbox.send(self.root, "PO", "relay",
                         "[bloqueo] skill atrasada en 1 commits", VIEJO)
        inbox.ack(self.root, "PO", [mid], when=VIEJO, actor="PO")
        self.assertNotIn(("PO", mid, "relay"), self.pendientes())

    def test_bloqueo_de_remitente_inventado_no_escala_al_dueno(self):
        """Un proceso nuevo con firma propia no abre una obligación vencida."""
        mid = inbox.send(self.root, "PO", "proceso-nuevo",
                         "[bloqueo] skill atrasada sin salida", VIEJO)
        inbox.ack(self.root, "PO", [mid], when=VIEJO, actor="PO")
        lineas, _flags = inbox.diagnostico(self.root, today=HOY)
        self.assertFalse([l for l in lineas if "pendiente:" in l and mid in l], lineas)
        self.assertEqual(self.escaladas(), [])

    def test_bloqueo_de_pm_sin_salida_si_exige(self):
        """La puerta no se abre a silenciar personas: un PM sigue exigiendo."""
        mid = inbox.send(self.root, "PO", "PM-urgencias",
                         "[bloqueo] espero la base ¿cuál?", VIEJO)
        self.assertIn(("PO", mid, "PM-urgencias"), self.pendientes())
        lineas, _flags = inbox.diagnostico(self.root, today=HOY)
        self.assertTrue([l for l in lineas if "pendiente:" in l and mid in l], lineas)
        self.assertTrue(any(mid in m.text for _pm, m in self.escaladas()))

    def test_bloqueo_de_dev_sigue_exigiendo(self):
        """Un `dev-*` también es identidad que responde, no proceso de sistema."""
        mid = inbox.send(self.root, "PM-ejecutable", "dev-X",
                         "[bloqueo] sin commit", VIEJO)
        self.assertIn(("PM-ejecutable", mid, "dev-X"), self.pendientes())


if __name__ == "__main__":
    unittest.main()
