"""DRENAR-SOLO-FONDO: la cola del gate la drena solo el fondo.

Candados deterministas, sin procesos reales ni sleeps: dos hilos con `flock`
sobre la misma gestión simulan dos drenadores y un doble de `_ejecutar` hace
determinista la carrera. El fondo se reconoce por el argv del job de launchd
(`barrido.py --fondo`), sin mirar variables de ningún harness.

Rojo sin el fix: `avanzar` por CLI y `drenar(fondo=False)` drenaban igual; con
el fix se rechazan con el mensaje y la cola queda intacta.
"""
import contextlib
import io
import os
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[3]

import gate.drain as drenaje_fondo  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

DEV_ARGV = [str(SCRIPTS / "gate/queue.py"), "avanzar", "<gestion>"]
FONDO_ARGV = [str(SCRIPTS / "relay.py"), "barrido", "--fondo"]


class DrenarSoloFondoBase(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gest = str(base / "gestion")
        os.makedirs(self.gest)
        config_local(self.project).write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s scripts/tests"\n'
            % self.gest)
        self._hijo = mock.patch.object(
            gate_cola, "_correr_hijo",
            side_effect=lambda g, p: gate_cola._ejecutar(p))
        self._hijo.start()
        self.addCleanup(self._hijo.stop)
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def encolar(self, n):
        return gate_cola.encolar(self.project, sha=str(n) * 40, tipo="entrega",
                                 etapa="entrega")

    def estados(self):
        return [p["estado"] for p in gate_cola._leer(self.gest)]

    def cli(self, argv_proceso):
        err = io.StringIO()
        with mock.patch.object(sys, "argv", argv_proceso), \
             contextlib.redirect_stderr(err):
            rc = gate_cola.main(["avanzar", self.gest])
        return rc, err.getvalue()


class SoloFondoTest(DrenarSoloFondoBase):
    def test_avanzar_fuera_del_fondo_se_rechaza_sin_tocar_la_cola(self):
        """Rojo sin el fix: el CLI del dev drenaba los dos pedidos."""
        for n in range(2):
            self.encolar(n)
        with mock.patch.object(
                gate_cola, "_ejecutar",
                side_effect=AssertionError("drenó fuera del fondo")) as ejecuta:
            rc, err = self.cli(DEV_ARGV)
        self.assertEqual(rc, 2)
        self.assertIn("la cola la drena solo el fondo", err)
        ejecuta.assert_not_called()
        self.assertEqual(self.estados(), ["encolado", "encolado"])

    def test_drenar_por_funcion_fuera_del_fondo_se_rechaza(self):
        """El guard también vive en la función, no solo en el CLI."""
        self.encolar(0)
        err = io.StringIO()
        with contextlib.redirect_stderr(err), mock.patch.object(
                gate_cola, "_ejecutar",
                side_effect=AssertionError("drenó fuera del fondo")) as ejecuta:
            self.assertEqual(gate_cola.drenar([self.gest], fondo=False), [])
        self.assertIn("la cola la drena solo el fondo", err.getvalue())
        ejecuta.assert_not_called()
        self.assertEqual(self.estados(), ["encolado"])

    def test_criterio_del_fondo_es_el_argv_del_job_no_el_harness(self):
        self.assertTrue(drenaje_fondo.es_fondo(FONDO_ARGV))
        self.assertFalse(drenaje_fondo.es_fondo(DEV_ARGV))
        self.assertFalse(drenaje_fondo.es_fondo(
            [str(SCRIPTS / "gate/queue.py"), "avanzar", self.gest, "--fondo"]))
        self.assertFalse(drenaje_fondo.es_fondo([]))


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class UnSoloDrenadorTest(DrenarSoloFondoBase):
    def test_dos_drenadores_del_fondo_el_segundo_no_toca_la_cola(self):
        """Con el lock, el segundo dueño del fondo sale sin reclamar."""
        with mock.patch.object(umbrales, "gate_concurrencia", 1):
            for n in range(2):
                self.encolar(n)
            dentro = threading.Event()
            liberar = threading.Event()
            vistos = []

            def falso(pedido):
                vistos.append(pedido["id"])
                if len(vistos) == 1:
                    dentro.set()
                    if not liberar.wait(5):
                        raise AssertionError("no liberaron al primer drenador")
                return "ok", ""

            res, fuera = {}, {}

            def correr(n):
                buf = io.StringIO()
                with mock.patch.object(sys, "argv", FONDO_ARGV), \
                     contextlib.redirect_stdout(buf):
                    res[n] = gate_cola.main(["avanzar", self.gest])
                fuera[n] = buf.getvalue()

            with mock.patch.object(gate_cola, "_ejecutar", side_effect=falso):
                primero = threading.Thread(target=correr, args=(1,))
                primero.start()
                try:
                    self.assertTrue(dentro.wait(5))
                    segundo = threading.Thread(target=correr, args=(2,))
                    segundo.start()
                    segundo.join(timeout=5)
                    self.assertFalse(segundo.is_alive(), "el segundo no salió de inmediato")
                    self.assertEqual(res[2], 0)
                    self.assertIn("la cola la drena el worker", fuera[2])
                    self.assertEqual(len(vistos), 1, "el segundo ejecutó un pedido")
                    self.assertEqual(self.estados(), ["corriendo", "encolado"])
                finally:
                    liberar.set()
                    primero.join(timeout=5)
            self.assertFalse(primero.is_alive())
            self.assertEqual(self.estados(), ["ok", "ok"])

    def test_fondo_drenando_el_ajeno_sale_sin_tocar_la_cola(self):
        """Rojo sin el fix: el segundo (dev) llegaba al lock y drenaba."""
        with mock.patch.object(umbrales, "gate_concurrencia", 1):
            self.encolar(0)
            dentro = threading.Event()
            liberar = threading.Event()
            salida = {}

            vistos = []

            def falso(pedido):
                vistos.append(pedido["id"])
                if len(vistos) == 1:
                    dentro.set()
                    if not liberar.wait(5):
                        raise AssertionError("no liberaron al primer drenador")
                return "ok", ""

            def fondo():
                salida["hechos"] = gate_cola.avanzar(self.gest, fondo=True)

            with mock.patch.object(gate_cola, "_ejecutar", side_effect=falso):
                primero = threading.Thread(target=fondo)
                primero.start()
                try:
                    self.assertTrue(dentro.wait(5))
                    err = io.StringIO()
                    with contextlib.redirect_stderr(err):
                        rc = gate_cola.main(["avanzar", self.gest])
                    self.assertEqual(rc, 2)
                    self.assertIn("la cola la drena solo el fondo", err.getvalue())
                    self.assertEqual(len(vistos), 1, "el ajeno ejecutó un pedido")
                    self.assertEqual(self.estados(), ["corriendo"])
                finally:
                    liberar.set()
                    primero.join(timeout=5)
            self.assertFalse(primero.is_alive())
            self.assertEqual(salida["hechos"], [("G-1", "ok")])
            self.assertEqual(self.estados(), ["ok"])


if __name__ == "__main__":
    unittest.main()
