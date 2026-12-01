#!/usr/bin/env python3
"""CONSUMIDOR-CWD-NEUTRO: el drenador y el gate no heredan el cwd de quien entrega.

El 2026-11-27, `dev_worktree.py entregar` despertó al drenador desde el worktree
del dev; `wake_nucleo.terminar_procesos_worktree` mató al drenador y a los gates
de otros tickets al liberar ese worktree (G-1016/1017, G-1002/1004).

Candados (rojos sin el fix):
1. `asegurar` lanza el consumidor con un cwd distinto del cwd del llamador.
2. El reap del worktree del dev no alcanza al drenador ni al hijo del gate:
   la tabla pid→cwd se arma con lo que capturan los dobles de `Popen`.
3. `despertar` sube la generación en la raíz de gestión que lee el `correr` del
   drenador: el log registra «tomó g=1», no «tomó g=0».
"""
import contextlib
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import sweep.sweep as barrido  # noqa: E402
import core.consumer as consumidor  # noqa: E402
import gate.drain as drenaje_fondo  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import core.config as gestion  # noqa: E402
import harness  # noqa: E402
import sweep.skill_sync as skill_al_dia  # noqa: E402 -- CORTE-CAPAS-FONDO R2: dueño del evento instantanea
import wakeup.wake_loop as wake_nucleo  # noqa: E402


def _bajo(ruta, directorio):
    """Mismo criterio que `wake_nucleo._en_worktree`: igual o prefijo + separador."""
    ruta, directorio = os.path.realpath(ruta), os.path.realpath(directorio)
    return ruta == directorio or ruta.startswith(directorio + os.sep)


class _Hijo:
    """Doble del proceso del gate: solo `pid` y `wait`."""
    def __init__(self, pid):
        self.pid = pid

    def wait(self):
        return 0


class CwdNeutroTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.dev = base / "worktree-dev"   # cwd de `dev_worktree.py entregar`
        self.gest = base / "gestion"       # raíz de la gestión, estable
        self.dev.mkdir()
        self.gest.mkdir()
        (self.gest / ".sesiones").mkdir()  # la raíz existe antes de `asegurar`
        anterior = os.getcwd()
        os.chdir(self.dev)                 # el llamador corre dentro del worktree
        self.addCleanup(os.chdir, anterior)

    def _drenador(self):
        """Cwd que `asegurar` le pasa a Popen al lanzar el drenador."""
        vistos = []
        with mock.patch.object(gestion, "en_suite", return_value=False), \
             mock.patch.object(consumidor.subprocess, "Popen",
                               side_effect=lambda argv, **kw: vistos.append(kw)):
            consumidor.asegurar("gate-drenador", str(self.gest / ".sesiones"),
                                ["cmd"], log=str(self.gest / "drenador.log"))
        self.assertEqual(len(vistos), 1)
        return vistos[0].get("cwd")

    def _gate(self):
        """Cwd que `_correr_hijo` le pasa a Popen al lanzar un gate."""
        vistos = []

        def popen(argv, **kw):
            vistos.append(kw)
            return _Hijo(4242)

        with mock.patch.object(gate_cola.subprocess, "Popen", side_effect=popen), \
             mock.patch.object(skill_al_dia, "instantanea",
                               return_value=(None, None, contextlib.nullcontext())), \
             mock.patch.object(gate_cola, "_veredicto_hijo", return_value=("verde", "ok")):
            gate_cola._correr_hijo(str(self.gest), {"id": "x" * 40})
        self.assertEqual(len(vistos), 1)
        return vistos[0].get("cwd")

    def test_1_asegurar_no_hereda_el_cwd_del_llamador(self):
        cwd = self._drenador()
        self.assertIsNotNone(cwd, "Popen sin cwd: el drenador hereda el del llamador")
        self.assertTrue(os.path.isabs(cwd), f"cwd no absoluto: {cwd!r}")
        self.assertNotEqual(os.path.realpath(cwd), os.path.realpath(self.dev))
        self.assertFalse(_bajo(cwd, self.dev), f"cwd dentro del worktree del dev: {cwd}")

    def test_2_el_reap_del_dev_no_alcanza_al_drenador_ni_al_gate(self):
        drenador, gate = self._drenador(), self._gate()
        self.assertIsNotNone(drenador, "Popen sin cwd: el drenador hereda el del llamador")
        self.assertIsNotNone(gate, "Popen sin cwd: el gate hereda el del llamador")
        tabla = {101: drenador, 102: gate}
        matados = []
        with mock.patch.object(wake_nucleo, "_propios_y_ancestros",
                               return_value={os.getpid()}):  # sin `ps` real
            res = wake_nucleo.terminar_procesos_worktree(
                str(self.dev), tabla=tabla, gracia_s=0, dormir=lambda s: None,
                matar=lambda pid, sig: matados.append(pid))
        self.assertEqual(res["terminados"], [], f"reap alcanzó procesos fuera del worktree: {res}")
        self.assertEqual(matados, [], f"reap mató procesos fuera del worktree: {matados}")

    def test_3_despertar_y_drenar_leen_la_misma_generacion(self):
        """Una sola raíz: `despertar` sube g=1 y el `correr` del drenador lo lee."""
        gest, ses = str(self.gest), gate_cola._sesiones(str(self.gest))
        log = os.path.join(ses, "gate-drenador.log")
        with mock.patch.object(gestion, "en_suite", return_value=False), \
             mock.patch.object(harness, "sesion_actual", return_value=None):
            drenaje_fondo.despertar(gest, popen=lambda *a, **k: None)
        # `drenar` sin gates: se dobla `correr` para capturar la raíz que les pasa.
        raices = []
        with mock.patch.object(consumidor, "correr",
                               side_effect=lambda nombre, raiz, trabajar, **kw: raices.append(raiz)), \
             mock.patch.object(drenaje_fondo, "relevar", return_value=False), \
             mock.patch.object(barrido, "muestrear", return_value=None):
            gate_cola.drenar([gest])
        consumidor.correr(
            "gate-drenador", raices[0], lambda: consumidor.NO_CORRI,
            relanzar=lambda: None,
            ruta_candado=os.path.join(ses, "gate-drenador.lock"),
            log=log)
        self.assertIn("tomó g=1", Path(log).read_text(encoding="utf-8"))
        self.assertEqual(raices, [ses], "drenar no lee la generación donde escribe despertar")
        gen = Path(consumidor.ruta(ses, "gate-drenador", "gen"))
        self.assertEqual(gen.read_text(encoding="utf-8").strip(), "1")


if __name__ == "__main__":
    unittest.main()
