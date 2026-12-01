#!/usr/bin/env python3
"""EVENTOS-SIN-RELOJ P1: candados 1-6 de la primitiva y sus dos consumidores.

Todos con dobles: ni un proceso real ni `sleep`. Un evento que llega mientras
el dueño trabaja no lanza; el dueño suelta el flock y relee la generación.
"""
import contextlib
import fcntl
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.consumer as consumidor  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import core.config as gestion  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import core.projects as proyectos  # noqa: E402


def _libre(candado):
    try:
        with open(candado, "a+") as f:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return True
    except OSError:
        return False


class Base(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.raiz = self.temp.name
        self.log = os.path.join(self.raiz, "cons.log")
        self.lanzados = []

    def sin_suite(self):
        return mock.patch.object(gestion, "en_suite", return_value=False)

    def doble_popen(self, *argv, **kw):
        self.lanzados.append((argv, kw))

    def pulse(self, nombre, *, raiz=None, log=None):
        """El evento simulado, con el guard de suite vencido a propósito."""
        with self.sin_suite():
            consumidor.asegurar(nombre, raiz or self.raiz, ["cmd"],
                                log=log or self.log, popen=self.doble_popen)


class PrimitivaTest(Base):
    def test_1_evento_durante_el_trabajo_relanza_una_vez_al_salir(self):
        relanzados = []

        def trabajar():
            self.pulse("probador")
            return False

        with self.sin_suite():
            consumidor.correr("probador", self.raiz, trabajar,
                              relanzar=lambda: relanzados.append(1), log=self.log)
        self.assertEqual(self.lanzados, [])       # candado tomado: nadie lanza
        self.assertEqual(len(relanzados), 1)      # relee g0→g1 al soltar
        self.assertIn("relanza 0→1", Path(self.log).read_text(encoding="utf-8"))

    def test_2_pid_muerto_no_bloquea_al_que_llega(self):
        ruta = consumidor.ruta(self.raiz, "probador", "lock")
        Path(ruta).write_text("99999999\n", encoding="utf-8")
        with self.sin_suite():
            consumidor.correr("probador", self.raiz, lambda: False,
                              relanzar=lambda: None, log=self.log)
        self.assertTrue(_libre(ruta))
        self.pulse("probador")
        self.assertEqual(len(self.lanzados), 1)

    def test_3_tope_de_vueltas_sin_avance_y_reinicio_con_avance(self):
        relanzados = []

        def sin_avance():
            self.pulse("probador")
            return False

        with self.sin_suite():
            for _ in range(6):
                consumidor.correr("probador", self.raiz, sin_avance,
                                  relanzar=lambda: relanzados.append(1),
                                  log=self.log, tope=3)
        self.assertEqual(len(relanzados), 3)
        relanzados.clear()
        with self.sin_suite():
            consumidor.correr("probador", self.raiz, lambda: True,
                              relanzar=lambda: relanzados.append(1),
                              log=self.log, tope=3)
            consumidor.correr("probador", self.raiz, sin_avance,
                              relanzar=lambda: relanzados.append(1),
                              log=self.log, tope=3)
        self.assertEqual(len(relanzados), 2)


class LanzadorTest(Base):
    def setUp(self):
        super().setUp()
        self.root = os.path.join(self.raiz, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)

    def _tick(self, sids):
        cola = iter(sids)
        with mock.patch.object(lanzar, "lanzar_auto"), \
             mock.patch.object(lanzar, "try_launch_one",
                               side_effect=lambda *a, **kw: next(cola)) as lanza, \
             mock.patch.object(lanzar.proyectos, "suelto") as suelto:
            sid = lanzar.tick(self.root)
        return sid, lanza, suelto

    def test_4_un_evento_drena_tres_pedidos_con_cupo(self):
        sid, lanza, suelto = self._tick(["S-1", "S-2", "S-3", None])
        self.assertEqual(sid, "S-3")
        self.assertEqual(lanza.call_count, 4)  # tres lanzamientos y el que cierra
        suelto.assert_called_once_with("lanzar", self.root)  # un evento, un relevo

    def test_4_con_cupo_para_uno_lanza_uno_y_sale(self):
        sid, lanza, suelto = self._tick(["S-1", None])
        self.assertEqual(sid, "S-1")
        self.assertEqual(lanza.call_count, 2)  # un lanzamiento y el que cierra
        suelto.assert_called_once_with("lanzar", self.root)  # sin bucle de relanzos

    def test_6_tick_sin_lanzamiento_relanza_por_el_evento_recibido(self):
        def sin_lanzamiento(*a, **kw):
            self.pulse("lanzar", raiz=self.root,
                       log=os.path.join(self.root, ".lanzar", "tick.log"))
            return None

        with mock.patch.object(lanzar, "lanzar_auto"), \
             mock.patch.object(lanzar, "try_launch_one", side_effect=sin_lanzamiento), \
             mock.patch.object(lanzar.proyectos, "suelto") as suelto, \
             mock.patch("sys.stdout"):
            self.assertEqual(lanzar.main([self.root]), 0)
        suelto.assert_called_once_with("lanzar", self.root)


class GateTest(Base):
    def test_5_encolar_durante_el_drenado_no_deja_el_gato_varado(self):
        gest = self.raiz
        ses = gate_cola._sesiones(gest)
        log = os.path.join(ses, "gate-drenador.log")
        ruta = gate_cola._ruta_drenador(gest)
        relanzados = []
        with mock.patch.object(consumidor.subprocess, "Popen", side_effect=self.doble_popen):
            with contextlib.ExitStack() as pila:
                candados = pila.enter_context(contextlib.ExitStack())

                def trabajar():
                    self.assertIsNotNone(candados.enter_context(gate_cola._drenador(gest)))
                    gate_cola._despertar(gest)           # G-2 llega mientras G-1 corre
                    return []

                consumidor.correr(
                    "gate-drenador", ses, trabajar,
                    relanzar=lambda: relanzados.append(1),
                    ruta_candado=ruta, log=log, soltar=candados.close)
        self.assertEqual(self.lanzados, [])             # ocupado: nadie lanza
        self.assertEqual(len(relanzados), 1)            # al soltar, relee y releva
        self.assertIn("relanza", Path(log).read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
