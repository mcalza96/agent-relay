#!/usr/bin/env python3
"""DRENADOR-POR-EVENTO (FONDO-A-EVENTOS parte 3): encolar lanza el drenador ya.

2026-11-26 22:5x: la cola estuvo ~20 min con 5 encolados y 0 corriendo
(G-786 esperó 1218 s). `encolar` hacía `launchctl kickstart` del fondo, que no
hace nada si el fondo está en una pasada larga. Ahora `_despertar` lanza
`gate_cola.py drenar` en su propia sesión; el flock deja uno solo, y el que
drena relee al soltar el candado para no dejar varado lo encolado mientras salía.

Candados:
1. `_despertar` fuera de la suite lanza `gate_cola.py drenar` suelto (sesión
   propia) y no abre hilos; dentro de la suite no lanza nada.
2. `drenar` fuera de su propia sesión se rechaza (un dev no drena desde la suya).
3. Relectura al salir: con encolados y candado libre se re-ejecuta; con el
   candado tomado, sin encolados o tras 3 vueltas sin avance, no.
4. Estático: nadie despierta la cola por launchd (`kickstart`).
"""
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import drenaje_fondo  # noqa: E402
import gate_cola  # noqa: E402
import gestion  # noqa: E402

SCRIPTS = Path(__file__).resolve().parents[1]


def _sin_suite():
    return mock.patch.dict(os.environ, {k: v for k, v in os.environ.items()
                                        if k != gestion.TEST_REPO_ENV}, clear=True)


class DespertarTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.ses = self.temp.name

    def test_encolar_lanza_el_drenador_suelto_sin_hilo(self):
        llamadas, hilos = [], threading.active_count()
        with _sin_suite():
            drenaje_fondo.lanzar(self.ses, popen=lambda argv, **kw: llamadas.append((argv, kw)))
        (argv, kw), = llamadas
        self.assertEqual(argv[1:], [os.path.abspath(gate_cola.__file__), "drenar", "0"])
        self.assertTrue(kw["start_new_session"])
        self.assertEqual(threading.active_count(), hilos)

    def test_despertar_delega_en_el_lanzador(self):
        with mock.patch.object(drenaje_fondo, "lanzar") as lanzar:
            gate_cola._despertar(self.ses)
        lanzar.assert_called_once()

    def test_la_suite_no_lanza_el_drenador_real(self):
        llamadas = []
        with mock.patch.dict(os.environ, {gestion.TEST_REPO_ENV: "/repo"}):
            drenaje_fondo.lanzar(self.ses, popen=lambda *a, **kw: llamadas.append(a))
        self.assertEqual(llamadas, [])

    def test_drenar_fuera_de_su_sesion_se_rechaza(self):
        with mock.patch.object(gate_cola, "drenar") as drena, mock.patch("sys.stderr"):
            self.assertEqual(drenaje_fondo.drenar_suelto([], gestiones=[self.ses], lider=False), 2)
        drena.assert_not_called()


class RelecturaTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.gest = self.temp.name
        self.execs = []

    def correr(self, *, hechos, encolados, libre=True, vacias="0"):
        cola = [{"id": "G-1", "estado": "encolado"}] * encolados
        with mock.patch.object(gate_cola, "drenar", return_value=hechos), \
             mock.patch.object(gate_cola, "_leer", return_value=cola), \
             mock.patch.object(drenaje_fondo, "libre", return_value=libre), \
             mock.patch("builtins.print"):
            drenaje_fondo.drenar_suelto([vacias], gestiones=[self.gest], lider=True,
                                        reejecutar=lambda *a: self.execs.append(a))

    def test_encolado_al_salir_con_candado_libre_se_reejecuta(self):
        self.correr(hechos=[("G-1", "ok")], encolados=1)
        self.assertEqual(len(self.execs), 1)
        self.assertEqual(self.execs[0][1][-2:], ["drenar", "0"])

    def test_con_candado_tomado_no_se_reejecuta(self):
        self.correr(hechos=[("G-1", "ok")], encolados=1, libre=False)
        self.assertEqual(self.execs, [])

    def test_sin_encolados_sale(self):
        self.correr(hechos=[("G-1", "ok")], encolados=0)
        self.assertEqual(self.execs, [])

    def test_tres_vueltas_sin_avance_cortan_el_ciclo(self):
        self.correr(hechos=[], encolados=1, vacias="1")
        self.assertEqual(self.execs[0][1][-1], "2")
        self.correr(hechos=[], encolados=1, vacias="2")
        self.assertEqual(len(self.execs), 1)

    def test_libre_ve_el_candado_de_otro(self):
        with gate_cola._drenador(self.gest) as dueno:
            self.assertIsNotNone(dueno)
            visto = []
            t = threading.Thread(target=lambda: visto.append(drenaje_fondo.libre(self.gest)))
            t.start(); t.join()
        self.assertEqual(visto, [False])
        self.assertTrue(drenaje_fondo.libre(self.gest))


class SinLaunchdTest(unittest.TestCase):
    def test_nadie_despierta_la_cola_por_kickstart(self):
        for nombre in ("gate_cola.py", "proyectos.py"):
            self.assertNotIn("kickstart", (SCRIPTS / nombre).read_text(encoding="utf-8"), nombre)


if __name__ == "__main__":
    unittest.main()
