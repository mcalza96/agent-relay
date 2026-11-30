"""IDENTIDAD-NO-SE-HEREDA: ningún hijo hereda el buzón de quien lo lanza."""
import os
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import harness as puerto  # noqa: E402


class IdentidadNoSeHereda(unittest.TestCase):
    BASE = {"AGENT_RELAY_BUZON": "claude", "PM_LINE": "3", "PATH": "/bin"}

    def test_sin_propio_quita_la_identidad(self):
        limpio = puerto.entorno_sin_sesiones(env=dict(self.BASE), dir_adapters="no-existe")
        self.assertNotIn("AGENT_RELAY_BUZON", limpio)
        self.assertNotIn("PM_LINE", limpio)
        self.assertEqual(limpio["PATH"], "/bin")

    def test_con_harness_propio_tambien_la_quita(self):
        # el reinicio del servicio y el lanzador pasan su harness: aun así no hereda
        limpio = puerto.entorno_sin_sesiones("opencode", env=dict(self.BASE))
        self.assertNotIn("AGENT_RELAY_BUZON", limpio)
        self.assertNotIn("PM_LINE", limpio)

    def test_por_defecto_lee_el_entorno_del_proceso(self):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "claude"}):
            self.assertNotIn("AGENT_RELAY_BUZON", puerto.entorno_sin_sesiones("opencode"))


if __name__ == "__main__":
    unittest.main()
