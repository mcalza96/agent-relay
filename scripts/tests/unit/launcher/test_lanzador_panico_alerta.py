"""LANZADOR-PANICO-ALERTA: a broken planner warns the PO once per fact.

`lanzar_auto` with `board.launchable.lanzables` raising keeps returning `[]`
and leaves exactly one `[bloqueo]` message for the PO. A second tick with the
same error leaves a single message; a different error warns again.
"""
import os
import tempfile
import unittest
from unittest import mock

import board.launchable as lanzables  # noqa: E402
import core.projects as proyectos  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

ERROR = "relay lanzables: panicked at 'byte index 5 is not a char boundary'"
OTRO = "relay lanzables: connection refused"


class LanzadorPanicoAlertaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        self.error = ERROR
        parches = (
            mock.patch.object(lanzables, "lanzables",
                              side_effect=lambda *a, **k: self._romper()),
            mock.patch.object(inbox, "_gestion_de", return_value=self.gestion),
            mock.patch.object(wake_nucleo, "vivos_en", return_value=(0, "")),
            mock.patch.object(lanzar, "auto_apagado", return_value=None),
            mock.patch.object(proyectos, "suelto"),
        )
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def _romper(self):
        raise RuntimeError(self.error)

    def _avisos_po(self):
        return [m.text for m in inbox.messages(self.root, "PO")]

    def test_planificador_roto_devuelve_vacio_y_avisa_al_po_una_vez(self):
        self.assertEqual(lanzar.lanzar_auto(self.root, project="/repo/falso"), [])
        avisos = self._avisos_po()
        self.assertEqual(len(avisos), 1)
        self.assertTrue(avisos[0].startswith("[bloqueo]"), avisos)
        self.assertIn(ERROR, avisos[0])

    def test_segundo_tick_con_el_mismo_error_no_repite(self):
        lanzar.lanzar_auto(self.root, project="/repo/falso")
        lanzar.lanzar_auto(self.root, project="/repo/falso")
        self.assertEqual(len(self._avisos_po()), 1)

    def test_error_distinto_avisa_de_nuevo(self):
        lanzar.lanzar_auto(self.root, project="/repo/falso")
        self.error = OTRO
        lanzar.lanzar_auto(self.root, project="/repo/falso")
        avisos = self._avisos_po()
        self.assertEqual(len(avisos), 2)
        self.assertIn(OTRO, avisos[1])


if __name__ == "__main__":
    unittest.main()
