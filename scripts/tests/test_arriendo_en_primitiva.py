#!/usr/bin/env python3
"""ARRIENDO-EN-PRIMITIVA: el plazo se decide en `consumidor`, una sola vez.

Los tres consumidores (lanzador, drenador, despertador) pasan por la misma
primitiva. Reloj, vida, corte y lanzamiento se inyectan: ni procesos ni dormidas.
"""
import contextlib
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parent
sys.path.insert(0, str(AQUI.parent))
import consumidor  # noqa: E402
import gestion  # noqa: E402
import lanzar  # noqa: E402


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
    def test_1_dueno_vivo_con_plazo_vencido_se_releva_en_los_tres(self):
        for nombre, candado in self.consumidores():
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

    def test_4_el_arriendo_no_tiene_copia_en_los_consumidores(self):
        for nombre in ("lanzar.py", "gate_cola.py", "despertar.py", "tick_plazo.py"):
            fuente = (AQUI.parent / nombre).read_text(encoding="utf-8")
            self.assertNotIn("_escribir_arriendo", fuente, nombre)
            self.assertNotIn("_leer_arriendo", fuente, nombre)
            self.assertNotIn("SIGTERM", fuente, nombre)


if __name__ == "__main__":
    unittest.main()
