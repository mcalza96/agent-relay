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
import time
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


class RelojCheckTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.root = temporal.name
        self.repo = os.path.join(self.root, "repo")
        os.makedirs(os.path.join(self.repo, ".git"))
        self.ahora = time.time()
        self.marca = os.path.join(self.root, barrido.BARRIDO_MARCA)

    def _marca_en(self, ts):
        with open(self.marca, "w"):
            pass
        os.utime(self.marca, (ts, ts))

    def test_marca_vieja_hace_un_solo_check_y_archivo(self):
        self._marca_en(self.ahora - 10 * 300)
        with (mock.patch.object(inbox, "main", return_value=0) as check,
              mock.patch.object(archivar, "archive", return_value=["archivado"]) as archivo,
              mock.patch.object(barrido, "marcar_barrido"),
              mock.patch.object(barrido.wake_nucleo, "log")):
            salidas = barrido.reloj_check(self.repo, self.root, ahora=self.ahora)
        check.assert_called_once_with(["check", self.root, "--sin-barrido"])
        archivo.assert_called_once_with(self.repo, tables=True)
        self.assertEqual(salidas, ["archivado"])

    def test_check_y_archivar_se_llama_una_sola_vez(self):
        self._marca_en(self.ahora - 10 * 300)
        with mock.patch.object(barrido, "check_y_archivar", return_value=["hecho"]) as checar:
            salidas = barrido.reloj_check(self.repo, self.root, ahora=self.ahora)
        checar.assert_called_once_with(self.repo, self.root)
        self.assertEqual(salidas, ["hecho"])

    def test_marca_reciente_no_hace_check_ni_archivo(self):
        self._marca_en(self.ahora - 10)
        with (mock.patch.object(inbox, "main", return_value=0) as check,
              mock.patch.object(archivar, "archive", return_value=[]) as archivo):
            self.assertEqual(barrido.reloj_check(self.repo, self.root, ahora=self.ahora), [])
        check.assert_not_called()
        archivo.assert_not_called()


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
              mock.patch.object(barrido.motor, "despertar", side_effect=RuntimeError("boom")),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido, "_commitear_pendiente", return_value=[]),
              mock.patch.object(barrido, "check_y_archivar", side_effect=checar)):
            with self.assertRaisesRegex(RuntimeError, "boom"):
                barrido._barrer(self.repo, self.root)
        self.assertEqual(vistos, [(self.repo, self.root)])


class RelojEsDeEventosTest(unittest.TestCase):
    def test_plist_sigue_sin_start_interval(self):
        texto = proyectos.texto_plist_fondo(python="/usr/bin/python3", casa="/tmp/casa-check")
        self.assertIn("RunAtLoad", texto)
        self.assertNotIn("StartInterval", texto)


if __name__ == "__main__":
    unittest.main()
