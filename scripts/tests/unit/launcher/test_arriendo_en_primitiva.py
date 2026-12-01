#!/usr/bin/env python3
"""ARRIENDO-EN-PRIMITIVA: el plazo se decide en `consumidor`, una sola vez.

El plazo lo usa solo el lanzador (180 s). El drenador y el despertador no
tienen plazo: su turno puede durar mas que eso (suites de 104 a 492 s) y un
relevo por reloj mataria a un dueno sano. Reloj, vida, corte y lanzamiento se
inyectan: ni procesos ni dormidas.
"""
import contextlib
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parents[2]
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
import core.consumer as consumidor  # noqa: E402
import core.config as gestion  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido


class Base(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.raiz = self.temp.name
        self.log = os.path.join(self.raiz, "cons.log")
        self.lanzados, self.muertos = [], []

    def consumidores(self):
        return (("lanzar", os.path.join(self.raiz, ".lanzar", "lanzar.lock")),
                ("gate-drenador", os.path.join(self.raiz, ".sesiones", "gate-drenador.lock")),
                ("despertar", None))

    def doble_popen(self, *argv, **kw):
        self.lanzados.append(argv)

    def pulso(self, nombre, *, raiz=None, ruta_candado=None, ahora=200.0,
              es_vivo=None, matar=None):
        with mock.patch.object(gestion, "en_suite", return_value=False):
            consumidor.asegurar(
                nombre, raiz or self.raiz, ["cmd"], log=self.log,
                popen=self.doble_popen, ruta_candado=ruta_candado, ahora=ahora,
                es_vivo=es_vivo or (lambda pid: True),
                matar=matar or self.muertos.append)


class Candados(Base):
    def test_1_dueno_vivo_con_plazo_vencido_se_releva_en_el_lanzador(self):
        for nombre, candado in self.consumidores()[:1]:
            with self.subTest(nombre=nombre):
                Path(self.log).write_text("")
                path = consumidor.ruta_plazo(self.raiz, nombre, candado)
                consumidor._escribir_plazo(path, 111, 0.0, 100.0)
                self.pulso(nombre, ruta_candado=candado, ahora=200.0)
                self.assertEqual(self.muertos, [111])
                self.assertEqual(len(self.lanzados), 1)
                self.assertIn("plazo vencido", Path(self.log).read_text())
                self.lanzados.clear()
                self.muertos.clear()

    def test_2_con_plazo_vigente_un_segundo_asegurar_no_lanza(self):
        for nombre, candado in self.consumidores():
            with self.subTest(nombre=nombre):
                Path(self.log).write_text("")
                path = consumidor.ruta_plazo(self.raiz, nombre, candado)
                consumidor._escribir_plazo(path, 111, 200.0, 300.0)
                self.pulso(nombre, ruta_candado=candado, ahora=200.0)
                self.assertEqual(self.lanzados, [])
                self.assertEqual(self.muertos, [])
                self.assertIn("ocupado g=", Path(self.log).read_text())
                with contextlib.suppress(OSError):
                    os.remove(path)

    def test_3_lanzador_esperando_al_dev_no_bloquea_el_siguiente_pedido(self):
        root = os.path.join(self.raiz, "inbox")
        os.makedirs(os.path.join(root, ".lanzar"), exist_ok=True)
        candado = os.path.join(root, ".lanzar", "lanzar.lock")
        cola = iter(["S-1", None])
        with mock.patch.object(lanzar, "lanzar_auto"), \
             mock.patch.object(lanzar, "try_launch_one",
                               side_effect=lambda *a, **kw: next(cola)), \
             mock.patch.object(lanzar.proyectos, "suelto"):
            self.assertEqual(lanzar.tick(root), "S-1")
        # El dev sigue vivo, pero el arriendo y el flock se soltaron al drenar.
        self.assertFalse(os.path.exists(consumidor.ruta_plazo(root, "lanzar", candado)))
        self.pulso("lanzar", raiz=root, ruta_candado=candado, ahora=200.0)
        self.assertEqual(len(self.lanzados), 1)

    def test_5_drenador_vivo_con_turno_largo_no_se_releva_ni_se_mata(self):
        """Candado 3 de la enmienda 1: 200 s dentro del turno no vencen nada."""
        gestion_dir = self.raiz
        ses = os.path.join(gestion_dir, ".sesiones")
        real = consumidor.correr
        vistos = {}

        def trabajar_largo():
            with gate_cola._drenador(gestion_dir) as dueno:  # el flock, como el real
                self.assertIsNotNone(dueno)
                self.pulso("gate-drenador", raiz=ses, ahora=time.time() + 200.0,
                           ruta_candado=gate_cola._ruta_drenador(gestion_dir))
            vistos["listo"] = True
            return consumidor.NO_CORRI

        def espia(nombre, raiz, trabajar, **kw):
            return real(nombre, raiz, trabajar_largo, **kw)

        with mock.patch.object(gestion, "en_suite", return_value=False), \
             mock.patch.object(consumidor, "correr", espia):
            gate_cola.drenar([gestion_dir], fondo=True)
        self.assertTrue(vistos.get("listo"))
        self.assertEqual(self.lanzados, [])
        self.assertEqual(self.muertos, [])
        self.assertFalse(hasattr(umbrales, "gate_drenador_plazo_s"))
        self.assertFalse(hasattr(umbrales, "despertar_plazo_s"))

    def test_4_el_arriendo_no_tiene_copia_en_los_consumidores(self):
        for nombre in (script("lanzar"), "gate/queue.py", script("despertar"),
                       script("tick_plazo")):
            fuente = (AQUI.parent / nombre).read_text(encoding="utf-8")
            self.assertNotIn("_escribir_arriendo", fuente, nombre)
            self.assertNotIn("_leer_arriendo", fuente, nombre)
            self.assertNotIn("SIGTERM", fuente, nombre)


if __name__ == "__main__":
    unittest.main()
