#!/usr/bin/env python3
"""CHECK-PARADO: el reloj del check corre por evento, no por `inbox check`.

1. Con la marca vieja, `reloj_check` hace un solo check y archivo; con la
   reciente, no hace ninguno (reloj inyectado, sin dormir).
2. Una excepción antes del final de `_barrer` no salta el check.
3. El reloj es de eventos: el plist sigue con `RunAtLoad` y sin `StartInterval`.
(RUST-32 R4: el reloj de `state_notices` en el despertar (`reloj`,
`check-parado`, `revisar_alarma`) se retiró con el módulo; esas clases no se
restauran. La escalación vive en `relay avisos pasar`.)
"""
import os
import sys
import tempfile
import unittest
from unittest import mock


def setUpModule():
    # Los pone aquí, no a nivel de módulo: el gate corre desde scripts/tests.
    global barrido, inbox, archivar, proyectos, motor_recibos
    SCRIPTS = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    if SCRIPTS not in sys.path:
        sys.path.insert(0, SCRIPTS)
    import sweep.sweep as barrido
    import messaging.mailbox as inbox
    import board.archive as archivar
    import core.projects as proyectos
    from messaging import store as motor_recibos


class BarrerConCheckTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.root = temporal.name
        self.repo = os.path.join(self.root, "repo")
        os.makedirs(os.path.join(self.repo, ".git"))

    def test_excepcion_previa_no_salta_el_check(self):
        vistos = []

        def checar(repo, root):
            vistos.append((repo, root))
            return []

        with (mock.patch.object(barrido.wake_nucleo, "mailbox_root", return_value=self.root),
              mock.patch.object(barrido.harness, "_dir_adapters", return_value=[]),
              mock.patch.object(barrido.pm_sessions, "registry", return_value={}),
              mock.patch.object(motor_recibos, "retirar_huerfanos", return_value=[]),
              mock.patch.object(barrido.foco, "foco_coherente", return_value=[]),
              mock.patch.object(barrido, "_sincronizar_skill", return_value=[]),
              mock.patch.object(barrido, "verificar_harnesses", return_value=[]),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              # #1182 moved the wake out of the pass: the last stage before the drain fails instead.
              mock.patch.object(barrido, "_commitear_pendiente", side_effect=RuntimeError("boom")),
              mock.patch.object(barrido, "check_y_archivar", side_effect=checar)):
            with self.assertRaisesRegex(RuntimeError, "boom"):
                barrido._barrer(self.repo, self.root)
        self.assertEqual(vistos, [(self.repo, self.root)])


if __name__ == "__main__":
    unittest.main()
