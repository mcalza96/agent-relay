#!/usr/bin/env python3
"""Candado GATE-SIN-FRENAR-WAKES: mientras el gate drena siguen los despertares.

FONDO-UNICO prohíbe dos jobs de fondo: el drenaje se separa con un hilo del
mismo proceso, no con otro launchd. Mientras ese hilo vive, el hilo principal
repite la fase 1 (barrido y despertares) cada `StartInterval`. Todo es unitario:
el drenaje, el barrido y el despertar son dobles; ningún test lanza procesos.
"""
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
import despertar  # noqa: E402
import gate_cola  # noqa: E402
import proyectos  # noqa: E402
import umbrales  # noqa: E402


class GateSinFrenarWakesTest(unittest.TestCase):
    """Un solo proceso, un solo job: el hilo del gate no frena los wakes."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir_lider = os.path.join(self.tmp.name, "lider")
        os.makedirs(self.dir_lider)
        self.casa = os.path.join(self.tmp.name, "casa")
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "repo"))
        os.makedirs(os.path.join(self.repo, ".git"))
        self.ges = os.path.realpath(os.path.join(self.tmp.name, "ges"))
        self.root = os.path.join(self.ges, "inbox")
        os.makedirs(os.path.join(self.root, ".sesiones"))
        proyectos.registrar(self.repo, self.ges, casa=self.casa)
        self._viejos = {k: os.environ.get(k) for k in
                        ("AGENT_RELAY_DIR", "AGENT_RELAY_BARRIDO_DIR")}
        os.environ["AGENT_RELAY_DIR"] = os.path.join(self.tmp.name, "relay")
        os.environ["AGENT_RELAY_BARRIDO_DIR"] = self.dir_lider
        self.addCleanup(self._restaurar_entorno)
        self.cerrojo = threading.Lock()

    def _restaurar_entorno(self):
        for clave, valor in self._viejos.items():
            if valor is None:
                os.environ.pop(clave, None)
            else:
                os.environ[clave] = valor

    def _marca(self, buzon):
        ruta = os.path.join(self.root, barrido.MARCA_CORREO + buzon)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(json.dumps({"buzon": buzon, "ts": 1}) + "\n")
        return ruta

    def test_drenaje_en_hilo_y_fase_1_se_repite(self):
        """Rojo sin el fix: hoy una suite de >2 vueltas deja pasar los wakes."""
        tercera = threading.Event()
        terminado = threading.Event()
        pasos = []
        hilos_drenaje = []
        gestiones_vistas = []
        pasada = []

        def falso_barrer(repo):
            with self.cerrojo:
                n = len(pasos) + 1
                pasos.append((n, threading.current_thread().name,
                              terminado.is_set()))
            if n == 3:
                tercera.set()
            return []

        def falso_drenar(gestiones):
            hilos_drenaje.append(threading.current_thread().name)
            gestiones_vistas.append(list(gestiones))
            if not tercera.wait(timeout=2):
                raise AssertionError("la fase 1 no se repitió durante el drenaje")
            # PASADA-VIVA (M-4290): con el gate aún drenando, la fase 1 ya dejó
            # `ultima_pasada`; antes solo se anotaba al terminar y check alarmaba.
            pasada.append(proyectos._leer_estado(self.casa).get("ultima_pasada"))
            terminado.set()
            return ["G-1"]

        with (mock.patch.object(umbrales, "barrido_intervalo_s", 0.01),
              mock.patch.object(barrido, "barrer", side_effect=falso_barrer),
              mock.patch.object(gate_cola, "drenar", side_effect=falso_drenar)):
            salidas = barrido.barrer_fondo(casa=self.casa)

        self.assertEqual([n for n, _, _ in pasos], [1, 2, 3])
        self.assertEqual({h for _, h, _ in pasos}, {"MainThread"})
        self.assertEqual(hilos_drenaje, ["gate-fondo"])
        self.assertEqual([vivo for _, _, vivo in pasos], [False, False, False])
        self.assertEqual(gestiones_vistas, [[self.ges]])
        self.assertEqual(salidas[-1], "gate: 1 drenados")
        self.assertIsNotNone(pasada[0])
        # El gate no se tocó: mismo tope, misma cola, una sola llamada.
        self.assertEqual(umbrales.gate_concurrencia, 2)
        import inspect
        fuente = inspect.getsource(barrido.barrer_fondo)
        for prohibido in ("subprocess", "Popen", "launchctl"):
            self.assertNotIn(prohibido, fuente)

    def test_correo_durante_drenaje_despierta_antes_de_terminar(self):
        """El correo escrito mientras corre una suite genera su wake ya."""
        señal = threading.Event()
        drenaje_vivo = threading.Event()
        drenaje_vivo.set()
        despertares = []
        pasos = []

        def falso_barrer(repo):
            with self.cerrojo:
                n = len(pasos) + 1
                pasos.append(n)
            if n == 2:
                self._marca("PM-x")
            # La fase 1 atiende la marca en este mismo proceso, como `barrer`.
            barrido.atender_marcas_correo(self.root)
            if n == 2:
                señal.set()
            return []

        def falso_drenar(gestiones):
            if not señal.wait(timeout=2):
                raise AssertionError("no hubo segunda pasada durante el drenaje")
            drenaje_vivo.clear()
            return ["G-1"]

        def falso_despertar(root, buzon):
            despertares.append((buzon, drenaje_vivo.is_set()))
            return 0, "woke"

        with (mock.patch.object(umbrales, "barrido_intervalo_s", 0.01),
              mock.patch.object(barrido, "barrer", side_effect=falso_barrer),
              mock.patch.object(gate_cola, "drenar", side_effect=falso_drenar),
              mock.patch.object(despertar, "debe_despertar", return_value=True),
              mock.patch.object(despertar, "despertar", side_effect=falso_despertar)):
            salidas = barrido.barrer_fondo(casa=self.casa)

        self.assertIn(("PM-x", True), despertares,
                      "el correo del drenaje despertó después de que terminara el gate")
        self.assertGreaterEqual(len(pasos), 2)
        self.assertTrue(any(s.startswith("gate: 1 drenados") for s in salidas))

    def test_excepcion_en_gate_no_tumba_despertares(self):
        self._marca("PM-y")
        pasos = []
        despertares = []

        def falso_barrer(repo):
            pasos.append(1)
            barrido.atender_marcas_correo(self.root)
            return []

        def falso_drenar(gestiones):
            raise RuntimeError("gate roto")

        with (mock.patch.object(umbrales, "barrido_intervalo_s", 0.01),
              mock.patch.object(barrido, "barrer", side_effect=falso_barrer),
              mock.patch.object(gate_cola, "drenar", side_effect=falso_drenar),
              mock.patch.object(despertar, "debe_despertar", return_value=True),
              mock.patch.object(despertar, "despertar",
                                side_effect=lambda root, buzon: despertares.append(buzon)
                                or (0, "woke"))):
            salidas = barrido.barrer_fondo(casa=self.casa)

        self.assertEqual(pasos, [1])
        self.assertEqual(despertares, ["PM-y"])
        self.assertTrue(any("gate: error (gate roto)" in s for s in salidas))
        self.assertEqual(salidas[-1], "gate: 0 drenados")

    def test_excepcion_en_fase_1_no_tumba_gate(self):
        drenes = []

        def falso_drenar(gestiones):
            drenes.append(list(gestiones))
            return ["G-1"]

        with (mock.patch.object(umbrales, "barrido_intervalo_s", 0.01),
              mock.patch.object(barrido, "barrer", return_value=["woke"]),
              mock.patch.object(proyectos, "marcar",
                                side_effect=RuntimeError("marca rota")),
              mock.patch.object(gate_cola, "drenar", side_effect=falso_drenar)):
            salidas = barrido.barrer_fondo(casa=self.casa)

        self.assertEqual(drenes, [[self.ges]])
        self.assertTrue(any("fase 1: error (marca rota)" in s for s in salidas))
        self.assertEqual(salidas[-1], "gate: 1 drenados")

    def test_sin_lider_no_drena(self):
        with (mock.patch.object(barrido_lider, "soy_lider_fondo", return_value=False),
              mock.patch.object(barrido, "barrer") as barre,
              mock.patch.object(gate_cola, "drenar") as drena):
            salidas = barrido.barrer_fondo(casa=self.casa)
        self.assertEqual(salidas, ["no es líder del fondo, se omite esta vuelta"])
        barre.assert_not_called()
        drena.assert_not_called()


    def test_gate_arranca_antes_de_la_fase_1(self):
        """GATE-PRIMERO: rojo si la fase 1 corre antes de que el gate tome cupo."""
        orden = []
        drenando = threading.Event()

        def falso_drenar(gestiones):
            orden.append("gate")
            drenando.set()
            return []

        def falso_barrer(repo):
            drenando.wait(timeout=2)
            orden.append("fase 1")
            return []

        with (mock.patch.object(barrido, "barrer", side_effect=falso_barrer),
              mock.patch.object(gate_cola, "drenar", side_effect=falso_drenar)):
            barrido.barrer_fondo(casa=self.casa)
        self.assertEqual(orden[:2], ["gate", "fase 1"])


if __name__ == "__main__":
    unittest.main()
