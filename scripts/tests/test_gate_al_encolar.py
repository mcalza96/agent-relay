#!/usr/bin/env python3
"""GATE-AL-ENCOLAR: encolar despierta al job de fondo, no a un hilo del CLI.

2026-11-26 (informe on demand, Opus): desde las 12:15 hubo 22 tramos con cola
y 0 gates corriendo (mediana 121 s): `_despertar` drenaba en un hilo daemon del
CLI que encolaba, y ese hilo moría al salir el proceso; el pedido esperaba la
próxima vuelta de launchd. El fondo sigue siendo el único drenador
(FONDO-UNICO, DRENAR-SOLO-FONDO); encolar solo lo arranca ya.

Candados:
1. `_despertar` fuera de la suite pide `despertar_fondo` y no abre hilos.
2. Dentro de la suite (`TEST_REPO_ENV`) `despertar_fondo` no toca el fondo real.
3. `despertar_fondo` usa `kickstart` sin -k sobre la etiqueta del fondo y no
   lanza si launchctl falta.
"""
import os
import sys
import threading
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import gate_cola  # noqa: E402
import gestion  # noqa: E402
import proyectos  # noqa: E402


def _sin_suite():
    return mock.patch.dict(os.environ, {k: v for k, v in os.environ.items()
                                        if k != gestion.TEST_REPO_ENV}, clear=True)


class GateAlEncolarTest(unittest.TestCase):
    def test_encolar_despierta_al_fondo_sin_hilo(self):
        hilos = threading.active_count()
        with mock.patch.object(proyectos, "despertar_fondo") as fondo, \
             mock.patch.object(gate_cola, "avanzar") as avanzar:
            gate_cola._despertar("/no/existe")
        fondo.assert_called_once_with()
        avanzar.assert_not_called()
        self.assertEqual(threading.active_count(), hilos)

    def test_la_suite_no_despierta_al_fondo_real(self):
        llamadas = []
        with mock.patch.dict(os.environ, {gestion.TEST_REPO_ENV: "/repo"}):
            proyectos.despertar_fondo(ejecuta=lambda argv, **kw: llamadas.append(argv))
        self.assertEqual(llamadas, [])

    def test_kickstart_sin_k_sobre_la_etiqueta_del_fondo(self):
        llamadas = []
        with _sin_suite():
            proyectos.despertar_fondo(ejecuta=lambda argv, **kw: llamadas.append(argv))
        self.assertEqual(llamadas, [["launchctl", "kickstart",
                                     f"gui/{os.getuid()}/{proyectos.ETIQUETA_FONDO}"]])

    def test_sin_launchctl_no_lanza(self):
        intentos = []

        def falta(argv, **kw):
            intentos.append(argv[0])
            raise FileNotFoundError(argv[0])
        with _sin_suite():
            self.assertIsNone(proyectos.despertar_fondo(ejecuta=falta))
        self.assertEqual(intentos, ["launchctl"])


if __name__ == "__main__":
    unittest.main()
