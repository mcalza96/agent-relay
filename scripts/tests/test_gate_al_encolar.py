#!/usr/bin/env python3
"""DRENADOR-POR-EVENTO (FONDO-A-EVENTOS parte 3): encolar despierta al drenador ya.

2026-11-26 22:5x: la cola estuvo ~20 min con 5 encolados y 0 corriendo
(G-786 esperó 1218 s). Hoy `encolar` llama a `_despertar`, que entra por la
primitiva `consumidor.asegurar`: el evento incrementa la generación y lanza
solo si el candado está libre; si está tomado, el dueño relee al salir.

Candados:
1. `_despertar` fuera de la suite asegura el drenador suelto (sesión propia) y
   no abre hilos; dentro de la suite no lanza nada.
2. `drenar` fuera de su propia sesión se rechaza (un dev no drena desde la suya).
3. Relectura al salir: el evento durante el trabajo no lanza; al soltar, la
   generación cambia y `correr` relanza. Tope de 3 vueltas sin avance.
4. Estático: nadie despierta la cola por launchd (`kickstart`).
"""
import fcntl
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import consumidor  # noqa: E402
import drenaje_fondo  # noqa: E402
import gate_cola  # noqa: E402
import gestion  # noqa: E402

SCRIPTS = Path(__file__).resolve().parents[1]


def _libre(candado):
    try:
        with open(candado, "a+") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return True
    except OSError:
        return False


def _sin_suite():
    return mock.patch.object(gestion, "en_suite", return_value=False)


class DespertarTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.ses = self.temp.name

    def test_encolar_lanza_el_drenador_suelto_sin_hilo(self):
        llamadas, hilos = [], threading.active_count()
        with _sin_suite(), mock.patch.object(
                consumidor.subprocess, "Popen",
                side_effect=lambda argv, **kw: llamadas.append((argv, kw))):
            drenaje_fondo.despertar(self.ses)
        (argv, kw), = llamadas
        self.assertEqual(argv, drenaje_fondo._argv_drenar(0))
        self.assertTrue(kw["start_new_session"])
        self.assertEqual(threading.active_count(), hilos)

    def test_despertar_delega_en_la_primiti(self):
        with mock.patch.object(drenaje_fondo, "despertar") as despertar:
            gate_cola._despertar(self.ses)
        despertar.assert_called_once_with(self.ses)

    def test_la_suite_no_lanza_el_drenador_real(self):
        llamadas = []
        with mock.patch.object(gestion, "en_suite", return_value=True), \
             mock.patch.object(consumidor.subprocess, "Popen",
                               side_effect=lambda *a, **kw: llamadas.append(a)):
            drenaje_fondo.despertar(self.ses)
        self.assertEqual(llamadas, [])

    def test_drenar_fuera_de_su_sesion_se_rechaza(self):
        with mock.patch("sys.stderr"):
            self.assertEqual(gate_cola.drenar([self.ses], fondo=False), [])


class RelecturaTest(unittest.TestCase):
    """Los 5 casos de `drenar_suelto`/`libre` pasan a la primitiva (candados 1-3)."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.raiz = self.temp.name
        self.log = os.path.join(self.raiz, "gate-drenador.log")
        self.execs = []

    def correr(self, *, avance=False, evento=False, tope=3):
        def trabajar():
            if evento:
                with _sin_suite():
                    consumidor.asegurar("gate-drenador", self.raiz, ["cmd"],
                                        log=self.log, popen=lambda *a, **kw: self.execs.append(a))
            return avance
        with _sin_suite():
            consumidor.correr("gate-drenador", self.raiz, trabajar,
                              relanzar=lambda: self.execs.append("relanza"),
                              log=self.log, tope=tope)

    def test_evento_durante_el_trabajo_no_lanza_y_al_salir_relanza(self):
        self.correr(evento=True)
        self.assertEqual(self.execs, ["relanza"])

    def test_candado_tomado_no_lanza_al_evento(self):
        with consumidor.candado(self.raiz, "gate-drenador"):
            with _sin_suite():
                consumidor.asegurar("gate-drenador", self.raiz, ["cmd"],
                                    log=self.log, popen=lambda *a, **kw: self.execs.append(a))
        self.assertEqual(self.execs, [])

    def test_sin_evento_no_relanza(self):
        self.correr()
        self.assertEqual(self.execs, [])

    def test_tres_vueltas_sin_avance_cortan_el_ciclo(self):
        for _ in range(6):
            self.execs.clear()
            self.correr(evento=True)
        self.assertEqual(self.execs, [])

    def test_libre_ve_el_candado_de_otro(self):
        ruta = consumidor.ruta(self.raiz, "gate-drenador", "lock")
        with consumidor.candado(self.raiz, "gate-drenador") as dueno:
            self.assertIsNotNone(dueno)
            visto = []
            t = threading.Thread(target=lambda: visto.append(_libre(ruta)))
            t.start()
            t.join()
        self.assertEqual(visto, [False])
        self.assertTrue(_libre(ruta))


class SinLaunchdTest(unittest.TestCase):
    def test_nadie_despierta_la_cola_por_kickstart(self):
        for nombre in ("gate/queue.py", "proyectos.py"):
            self.assertNotIn("kickstart", (SCRIPTS / nombre).read_text(encoding="utf-8"), nombre)


if __name__ == "__main__":
    unittest.main()
