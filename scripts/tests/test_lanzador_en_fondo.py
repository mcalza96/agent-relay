#!/usr/bin/env python3
"""LANZADOR-EN-FONDO: el fondo corre el tick de cada gestión registrada.

Decisión del dueño 2026-11-26 (alternativa A): el fondo es el dueño del ciclo,
el plugin todavía dispara (conviven protegidos por `.tick.lock`) y la
notificación del buzón no se mueve. Un encolar a mano despacha en el acto.

Candado determinista, sin procesos reales ni sleeps: dos gestiones registradas
y un doble de `lanzar.tick` comprueban que una pasada corre exactamente un tick
por gestión, uno detrás de otro, con el `project` del registro aunque el fondo
corra desde otra carpeta. Un flock real sobre `.tick.lock` comprueba que el
tick manual y el del fondo comparten el mismo candado.
"""
import fcntl
import json
import os
import sys
import tempfile
import threading
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)
import barrido  # noqa: E402
import barrido_lider  # noqa: E402
import lanzar  # noqa: E402
import proyectos  # noqa: E402


class LanzadorEnFondoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.casa = os.path.join(self.tmp.name, "casa")
        os.makedirs(self.casa)
        self.entradas = []
        for nombre in ("alpha", "beta"):
            repo = os.path.realpath(os.path.join(self.tmp.name, nombre))
            os.makedirs(os.path.join(repo, ".git"))
            ges = os.path.realpath(os.path.join(self.tmp.name, "ges-" + nombre))
            os.makedirs(os.path.join(ges, "inbox"))
            proyectos.registrar(repo, ges, casa=self.casa)
            self.entradas.append((repo, ges))
        self.otra_carpeta = os.path.join(self.tmp.name, "donde-corre-el-fondo")
        os.makedirs(self.otra_carpeta)

    def _buzon(self, nombre):
        root = os.path.join(self.tmp.name, nombre, "inbox")
        os.makedirs(os.path.join(root, ".lanzar"), exist_ok=True)
        return root

    def test_una_pasada_corre_un_tick_por_gestion_en_serie(self):
        """Dos gestiones, un tick cada una, nunca dos a la vez, project del registro."""
        entraron = []
        primero = threading.Event()
        liberar = threading.Event()

        def falso_tick(root, project=None):
            entraron.append((os.path.realpath(root), os.path.realpath(project)))
            if len(entraron) == 1:
                primero.set()
                if not liberar.wait(3):
                    raise AssertionError("el segundo tick nunca se liberó")
            return None

        cwd = os.getcwd()
        try:
            os.chdir(self.otra_carpeta)  # el fondo corre desde otra carpeta
            with (mock.patch.object(lanzar, "tick", side_effect=falso_tick),
                  mock.patch.object(barrido, "barrer", return_value=[])):
                hilo = threading.Thread(target=barrido._pasada_barrido_fondo,
                                        args=(self.casa,))
                hilo.start()
                self.assertTrue(primero.wait(3))
                # El primer tick sigue dentro: el segundo NO puede haber entrado.
                self.assertEqual(len(entraron), 1, entraron)
                liberar.set()
                hilo.join(3)
        finally:
            os.chdir(cwd)
        self.assertFalse(hilo.is_alive())
        esperado = [(os.path.realpath(os.path.join(e["gestion"], "inbox")),
                     os.path.realpath(e["repo"]))
                    for e in proyectos.lista(casa=self.casa)]
        self.assertEqual(len(esperado), 2)
        self.assertEqual(entraron, esperado)

    def test_encolar_a_mano_despacha_el_tick_sin_esperar_al_fondo(self):
        """`inbox.py lanzar` vía `--kick`: tick en el acto, sin vuelta del fondo."""
        root = self._buzon("manual")
        repo = self.entradas[0][0]
        with open(os.path.join(root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"id": "T-1", "project": repo}) + "\n")
        vistos = []

        def falso_tick(r, project=None):
            vistos.append((os.path.realpath(r), project))

        with (mock.patch.object(lanzar, "tick", side_effect=falso_tick),
              mock.patch.object(barrido_lider, "soy_lider", return_value=False),
              mock.patch.object(barrido, "barrer",
                                side_effect=AssertionError("no debe barrer"))):
            barrido.kick(root)  # sin líder: igual despacha el tick de su gestión

        self.assertEqual(vistos, [(os.path.realpath(root), repo)])

    def test_tick_manual_y_del_fondo_comparten_el_mismo_lock(self):
        """Un `.tick.lock` tomado por otro lanzador impide el despacho."""
        root = self._buzon("candado")
        with open(os.path.join(root, ".lanzar", lanzar.TICK_LOCK), "a+") as fh:
            fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
            with mock.patch.object(lanzar, "try_launch_one") as lanza:
                self.assertIsNone(lanzar.tick(root, project=self.entradas[0][0]))
            lanza.assert_not_called()
        with open(os.path.join(root, ".lanzar", lanzar.TICK_LOG), encoding="utf-8") as f:
            self.assertIn("otro tick en curso", f.read())

    def test_cli_y_fondo_llaman_al_mismo_tick(self):
        """El plugin (CLI) y el fondo comparten el único punto de despacho."""
        repo, ges = self.entradas[0]
        root = os.path.join(ges, "inbox")
        with (mock.patch.object(lanzar.barrido_lider, "soy_lider", return_value=True),
              mock.patch.object(lanzar.carga, "registrar"),
              mock.patch.object(lanzar, "tick", return_value="S-1") as tick):
            self.assertEqual(lanzar.main([root, "--repo", repo]), 0)
        tick.assert_called_once_with(root, project=repo)


if __name__ == "__main__":
    unittest.main()
