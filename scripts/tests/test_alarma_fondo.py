#!/usr/bin/env python3
"""ALARMA-FONDO: si el fondo deja de pasar, el PO se entera en minutos.

Candados con reloj inyectado, plist simulado y buzón aislado. Ningún test lanza
el job real ni corre la suite completa.
"""
import datetime
import json
import os
import plistlib
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)
import barrido       # noqa: E402
import barrido_lider  # noqa: E402
import gate_cola      # noqa: E402
import inbox         # noqa: E402
import panel         # noqa: E402
import proyectos     # noqa: E402

AHORA = datetime.datetime(2026, 11, 26, 13, 30, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.casa = os.path.join(self.tmp.name, "casa")
        os.makedirs(self.casa)
        self.ges = os.path.join(self.tmp.name, "ges")
        self.root = os.path.join(self.ges, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.ges, ".sesiones"))
        self.agentes = os.path.join(self.tmp.name, "LaunchAgents")
        os.makedirs(self.agentes)
        with open(os.path.join(self.agentes, proyectos.ETIQUETA_FONDO + ".plist"),
                  "wb") as f:
            plistlib.dump({"StartInterval": 120}, f)
        claves = ("AGENT_RELAY_DIR", "GESTION", "SCRUM_TEST_REPO")
        self._viejos = {k: os.environ.get(k) for k in claves}
        os.environ["AGENT_RELAY_DIR"] = self.casa
        os.environ["GESTION"] = self.ges
        os.environ["SCRUM_TEST_REPO"] = "1"
        self.addCleanup(self._restaurar)

    def _restaurar(self):
        for k, v in self._viejos.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v

    def _estado(self, epoch=None, resultado="ok", **extra):
        datos = {"turno": 1, "proyectos": {}}
        if epoch is not None:
            datos["ultima_pasada"] = {"epoch": epoch, "resultado": resultado}
        datos.update(extra)
        with open(proyectos.ruta_estado(self.casa), "w", encoding="utf-8") as f:
            json.dump(datos, f)
        return datos

    def _leer(self):
        with open(proyectos.ruta_estado(self.casa), encoding="utf-8") as f:
            return json.load(f)

    def _check(self, hoy):
        enviados = []

        def enviar(root, to, sender, texto, when=None):
            enviados.append((root, to, sender, texto))
            return "M-1"

        with mock.patch.object(inbox, "send", side_effect=enviar):
            flags = inbox.check(self.root, 4, today=hoy)
        return flags, enviados


class UmbralTest(Base):
    def test_umbral_es_tres_veces_start_interval_del_plist(self):
        self.assertEqual(inbox.intervalo_fondo(agentes=self.agentes), 120)
        self._estado(epoch=AHORA.timestamp() - 400)
        flags, _ = self._check(AHORA)
        self.assertIn("umbral 360 s", flags[0])

    def test_sin_plist_cae_a_la_cadencia_unica(self):
        self.assertIsNone(inbox.intervalo_fondo(agentes=self.tmp.name))
        with mock.patch.object(inbox, "intervalo_fondo", return_value=None):
            self._estado(epoch=AHORA.timestamp() - 400)
            flags, _ = self._check(AHORA)
        self.assertIn("umbral 360 s", flags[0])


class CandadoUnoTest(Base):
    """Con pasada vieja: FLAG y un solo [bloqueo] aunque corra dos veces."""

    def test_flag_y_un_solo_bloqueo_en_dos_checks(self):
        epoch = AHORA.timestamp() - 400
        self._estado(epoch=epoch)
        f1, e1 = self._check(AHORA)
        f2, e2 = self._check(AHORA)
        self.assertEqual(len(f1), 1)
        self.assertEqual(len(f2), 1)
        self.assertIn("fondo", f1[0])
        self.assertIn("fondo", f2[0])
        todos = e1 + e2
        self.assertEqual(len(todos), 1)
        self.assertEqual(todos[0][1], "PO")
        self.assertIn("[bloqueo]", todos[0][3])

    def test_nueva_caida_tras_una_pasada_da_un_bloqueo_nuevo(self):
        epoch = AHORA.timestamp() - 400
        self._estado(epoch=epoch)
        _, primero = self._check(AHORA)
        # Una pasada nueva refresca la marca (y borra `alarma_fondo`).
        self._estado(epoch=AHORA.timestamp())
        _, segundo = self._check(AHORA + datetime.timedelta(seconds=400))
        self.assertEqual(len(primero), 1)
        self.assertEqual(len(segundo), 1)
        self.assertEqual(self._leer()["alarma_fondo"]["epoch"], AHORA.timestamp())


class CandadoDosTest(Base):
    """Con pasada reciente no emite nada."""

    def test_pasada_reciente_no_flag_ni_bloqueo(self):
        self._estado(epoch=AHORA.timestamp() - 100)
        flags, enviados = self._check(AHORA)
        self.assertEqual(flags, [])
        self.assertEqual(enviados, [])
        self.assertNotIn("alarma_fondo", self._leer())

    def test_en_el_umbral_no_emite(self):
        self._estado(epoch=AHORA.timestamp() - 360)
        flags, enviados = self._check(AHORA)
        self.assertEqual(flags, [])
        self.assertEqual(enviados, [])


class CandadoTresTest(Base):
    """Una pasada del fondo con reloj simulado actualiza `ultima_pasada`."""

    def test_pasada_actualiza_epoch_y_resultado(self):
        repo = os.path.join(self.tmp.name, "repo")
        os.makedirs(os.path.join(repo, ".git"))
        proyectos.registrar(repo, os.path.join(self.tmp.name, "ges-otra"),
                            casa=self.casa)
        ahora = AHORA.timestamp()
        self._estado()
        with (mock.patch.object(barrido_lider, "soy_lider_fondo",
                                return_value=True),
              mock.patch.object(barrido, "barrer", return_value=[]),
              mock.patch.object(gate_cola, "drenar", return_value=[])):
            salidas = barrido.barrer_fondo(casa=self.casa, ahora=ahora)
        self.assertTrue(any("gate:" in s for s in salidas))
        pasada = self._leer()["ultima_pasada"]
        self.assertEqual(pasada["epoch"], ahora)
        self.assertEqual(pasada["resultado"], "ok")

    def test_pasada_limpia_la_alarma_para_la_siguiente_caida(self):
        epoch = AHORA.timestamp() - 400
        self._estado(epoch=epoch,
                     alarma_fondo={"epoch": epoch, "buzones": [self.root]})
        ahora = AHORA.timestamp()
        with (mock.patch.object(barrido_lider, "soy_lider_fondo",
                                return_value=True),
              mock.patch.object(barrido, "barrer", return_value=[]),
              mock.patch.object(gate_cola, "drenar", return_value=[])):
            barrido.barrer_fondo(casa=self.casa, ahora=ahora)
        self.assertNotIn("alarma_fondo", self._leer())


class PanelTest(Base):
    def test_panel_muestra_la_antiguedad(self):
        self._estado(epoch=AHORA.timestamp() - 400)
        foto = panel.Panel(self.ges, ahora=AHORA, casa=self.casa).refresco()
        self.assertAlmostEqual(foto["ultima_pasada"]["edad_s"], 400, places=1)
        texto = panel.render(foto, 120, nombre="ges", cada=2.0)
        self.assertIn("última pasada hace", texto)
        self.assertIn("6,7 m", texto)

    def test_panel_sin_marca_no_muestra_nada_nuevo(self):
        self._estado()
        foto = panel.Panel(self.ges, ahora=AHORA, casa=self.casa).refresco()
        self.assertNotIn("ultima_pasada", foto)
        self.assertNotIn("última pasada hace",
                         panel.render(foto, 120, nombre="ges", cada=2.0))


if __name__ == "__main__":
    unittest.main()
