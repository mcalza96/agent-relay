#!/usr/bin/env python3
"""CHECK-PARADO: el reloj del check corre por evento, no por `inbox check`.

1. Con la marca vieja, `reloj_check` hace un solo check y archivo; con la
   reciente, no hace ninguno (reloj inyectado, sin dormir).
2. Una excepción antes del final de `_barrer` no salta el check.
3. Un fallo del reloj no tumba el despertar y deja el error en `costo_fondo`.
4. La marca parada anota `check-parado`; `revisar_alarma` emite un solo
   `[al-dueño]` por episodio.
5. El reloj es de eventos: el plist sigue con `RunAtLoad` y sin `StartInterval`.
"""
import os
import sys
import tempfile
import time
import types
import unittest
from unittest import mock


def setUpModule():
    # Los pone aquí, no a nivel de módulo: el gate corre desde scripts/tests.
    global barrido, estado_avisos, inbox, archivar, costo_fondo, despertar
    global al_dueno, ruteo, proyectos
    SCRIPTS = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    if SCRIPTS not in sys.path:
        sys.path.insert(0, SCRIPTS)
    import sweep.sweep as barrido
    import messaging.state_notices as estado_avisos
    import messaging.mailbox as inbox
    import board.archive as archivar
    import launcher.background_cost as costo_fondo
    import wakeup.wake as despertar
    import messaging.to_owner as al_dueno
    import messaging.routing as ruteo
    import core.projects as proyectos


CANDADO = "check:check-parado"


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
              mock.patch.object(barrido, "_sincronizar_skill", return_value=[]),
              mock.patch.object(barrido, "verificar_harnesses", return_value=[]),
              mock.patch.object(barrido.motor, "despertar", side_effect=RuntimeError("boom")),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido, "_commitear_pendiente", return_value=[]),
              mock.patch.object(barrido, "check_y_archivar", side_effect=checar),
              mock.patch.object(barrido.estado_avisos, "revisar_alarma", return_value=[])):
            with self.assertRaisesRegex(RuntimeError, "boom"):
                barrido._barrer(self.repo, self.root)
        self.assertEqual(vistos, [(self.repo, self.root)])


class EventoNoSeCaeTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.root = temporal.name

    def test_fallo_del_reloj_no_tumba_el_despertar_y_deja_error(self):
        with (mock.patch.object(estado_avisos, "reloj", side_effect=RuntimeError("reloj roto")),
              mock.patch.object(despertar, "_despertar", return_value=(0, "despertado")),
              mock.patch.object(costo_fondo, "anotar") as anotar):
            self.assertEqual(despertar.despertar(self.root, "PM-x"), (0, "despertado"))
        self.assertIn(mock.call("sweep", self.root, mock.ANY, "error"),
                      anotar.call_args_list)

    def test_buzon_sin_gestion_no_dispara_check(self):
        with (mock.patch.object(inbox, "main", return_value=0) as check,
              mock.patch.object(archivar, "archive", return_value=[]) as archivo):
            self.assertEqual(estado_avisos.reloj(self.root), [])
        check.assert_not_called()
        archivo.assert_not_called()


class EventoConGestionTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = temporal.name
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-x"))
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w"):
            pass
        self.repo = os.path.join(self.gestion, "repo")
        os.makedirs(os.path.join(self.repo, ".git"))

    def test_el_despertar_llama_al_reloj_del_buzon(self):
        with (mock.patch.object(estado_avisos, "reloj", return_value=[]) as reloj,
              mock.patch.object(despertar, "_despertar", return_value=(0, "despertado"))):
            despertar.despertar(self.root, "PM-x")
        reloj.assert_called_once_with(self.root)

    def test_con_gestion_registrada_el_evento_hace_el_check(self):
        ahora = time.time()
        marca = os.path.join(self.root, barrido.BARRIDO_MARCA)
        with open(marca, "w"):
            pass
        os.utime(marca, (ahora - 1000, ahora - 1000))
        registro = [{"repo": self.repo, "gestion": self.gestion}]
        with (mock.patch.object(proyectos, "lista", return_value=registro),
              mock.patch.object(inbox, "main", return_value=0) as check,
              mock.patch.object(archivar, "archive", return_value=[])):
            estado_avisos.reloj(self.root, ahora=ahora)
        check.assert_called_once_with(["check", self.root, "--sin-barrido"])


class AlarmaCheckParadoTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.root = temporal.name
        self.repo = os.path.join(self.root, "repo")
        os.makedirs(os.path.join(self.repo, ".git"))
        self.base = 1_000_000.0
        self.marca = os.path.join(self.root, barrido.BARRIDO_MARCA)

    def test_marca_parada_anota_y_la_reciente_no(self):
        with open(self.marca, "w"):
            pass
        os.utime(self.marca, (self.base, self.base))
        with mock.patch.object(barrido, "check_y_archivar", return_value=[]):
            barrido.reloj_check(self.repo, self.root, ahora=self.base + 1000)
        self.assertEqual([f["clave"] for f in estado_avisos.filas(self.root)], [CANDADO])
        os.utime(self.marca, (self.base + 1000, self.base + 1000))
        with mock.patch.object(barrido, "check_y_archivar", return_value=[]):
            barrido.reloj_check(self.repo, self.root, ahora=self.base + 1010)
        self.assertEqual([f["clave"] for f in estado_avisos.filas(self.root)], [CANDADO])

    def test_alarma_un_solo_dueno_por_episodio(self):
        for paso in range(9):
            estado_avisos.anotar(self.root, "check", "[al-dueño] reloj del check parado",
                                 objeto="check-parado", ahora=self.base + 100 * paso)
        enviadas = []
        marca = estado_avisos._marca_alarma(CANDADO, self.base)
        mensaje = types.SimpleNamespace(text=f"[al-dueño] previo {marca}")
        with (mock.patch.object(al_dueno, "asistente", return_value="asistente"),
              mock.patch.object(inbox, "messages", side_effect=[[], [mensaje]]),
              mock.patch.object(ruteo, "enviar",
                                side_effect=lambda *a, **k: enviadas.append(a[3]) or [CANDADO])):
            ts = self.base + 1000
            self.assertEqual(estado_avisos.revisar_alarma(self.root, ahora=ts), [CANDADO])
            self.assertEqual(estado_avisos.revisar_alarma(self.root, ahora=ts), [])
        self.assertEqual(len(enviadas), 1)
        self.assertIn("[al-dueño]", enviadas[0])


class RelojEsDeEventosTest(unittest.TestCase):
    def test_plist_sigue_sin_start_interval(self):
        texto = proyectos.texto_plist_fondo(python="/usr/bin/python3", casa="/tmp/casa-check")
        self.assertIn("RunAtLoad", texto)
        self.assertNotIn("StartInterval", texto)


if __name__ == "__main__":
    unittest.main()
