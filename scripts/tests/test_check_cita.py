"""Candados CHECK-CITA M-2064/M-2088 para respuestas posteriores citadas."""

import datetime
import json
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import inbox  # noqa: E402


class CheckCitaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w", encoding="utf-8") as f:
            json.dump({"corte_arranque": "2026-11-21 00:00 -0300"}, f)
        self.hoy = datetime.datetime(2026, 11, 21, 13, 0,
                                     tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
        self.bloqueo = inbox.send(self.root, "PM-a", "PO", "[bloqueo] espero decisión", "2026-11-21 10:00 -0300")

    def tearDown(self):
        self.tmp.cleanup()

    def escaladas(self):
        return [m for m in inbox.messages(self.root, "claude")
                if "escalar a claude" in m.text]

    def test_respuesta_citada_de_cualquier_remitente_no_se_escala(self):
        inbox.send(self.root, "externo", "integrador",
                   f"[respuesta] PM-a {self.bloqueo}: resuelto", "2026-11-21 11:00 -0300")
        inbox.diagnostico(self.root, today=self.hoy)
        self.assertEqual(self.escaladas(), [])

    def test_respuesta_id_pelado_en_buzon_ajeno_si_escala(self):
        # R2 / M-605: el ID se repite entre buzones; `[respuesta] M-1` en otro
        # buzón no cierra el `[bloqueo] M-1` de PM-a. La cita con buzón sí.
        inbox.send(self.root, "PM-b", "externo", f"[respuesta] {self.bloqueo}: resuelto",
                   "2026-11-21 11:00 -0300")
        inbox.diagnostico(self.root, today=self.hoy)
        self.assertEqual(len(self.escaladas()), 1)

    def test_bloqueo_sin_cita_se_escala(self):
        inbox.send(self.root, "externo", "integrador", "[respuesta] ya quedó resuelto",
                   "2026-11-21 11:00 -0300")
        inbox.diagnostico(self.root, today=self.hoy)
        self.assertEqual(len(self.escaladas()), 1)
        self.assertIn("PM-a M-1", self.escaladas()[0].text)

    def test_respuesta_citada_anterior_no_resuelve(self):
        inbox.send(self.root, "externo", "integrador", f"[respuesta] {self.bloqueo}: ya quedó",
                   "2026-11-21 09:00 -0300")
        inbox.diagnostico(self.root, today=self.hoy)
        self.assertEqual(len(self.escaladas()), 1)


if __name__ == "__main__":
    unittest.main()
