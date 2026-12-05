"""MERGE-URGENTE-NOCHE: the PO lands a fix alone only inside the owner's window."""
from datetime import datetime, timedelta
from pathlib import Path
import tempfile
import unittest

from worktree import night

AHORA = datetime(2026, 12, 5, 23, 0).astimezone()
PR = {"headRefName": "claude/FIX", "body": "...\nNeto: Python código 0, tests -3, Rust 0\n"}


class NocheTest(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.inbox = Path(self._tmp.name) / "inbox"
        self.inbox.mkdir()

    def tearDown(self):
        self._tmp.cleanup()

    def test_ventana_vence_sola_al_dia_siguiente(self):
        fin = night.abrir(self.inbox, "07:40", AHORA)
        self.assertEqual(fin - AHORA, timedelta(hours=8, minutes=40))
        self.assertEqual(night.vigente(self.inbox, AHORA), fin)
        self.assertIsNone(night.vigente(self.inbox, fin))

    def test_cada_condicion_faltante_rechaza_con_su_nombre(self):
        casos = [
            (False, PR, [], "claude", "ventana de noche cerrada"),
            (True, PR, [], "PM-rust", "solo el PO"),
            (True, {**PR, "headRefName": "dev/X"}, [], "claude", "no es claude/*"),
            (True, {**PR, "body": "sin neto"}, [], "claude", "no trae la línea"),
            (True, {**PR, "body": "Neto: Python código +4, tests 0"}, [], "claude", "suma Python"),
            (True, PR, ["a.py:3"], "claude", "sin reemplazo"),
        ]
        for abierta, pr, borrados, buzon, esperado in casos:
            with self.subTest(esperado=esperado):
                night._archivo(self.inbox).unlink(missing_ok=True)
                if abierta:
                    night.abrir(self.inbox, "07:40", AHORA)
                self.assertIn(esperado, night.rechazo(self.inbox, pr, borrados, buzon, "claude", AHORA) or "")
        self.assertIsNone(night.rechazo(self.inbox, PR, [], "claude", "claude", AHORA))


if __name__ == "__main__":
    unittest.main()
