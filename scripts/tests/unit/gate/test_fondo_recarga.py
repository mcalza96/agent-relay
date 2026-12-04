#!/usr/bin/env python3
"""Candado FONDO-RECARGA (R2): el fondo deja de drenar si la skill cambió.

La foto del HEAD la toma `gate_cola` al importarse; `avanzar` la compara antes
de reclamar cada lote. Rojo sin el fix: con 2 pedidos y `gate_concurrencia` 1,
si el HEAD cambia mientras corre el primero, `avanzar` sigue y reclama el
segundo con el código viejo. Con el fix, devuelve lo hecho y el segundo queda
en la cola (launchd relanza el proceso en ≤120 s con el código nuevo). Con el
mismo HEAD drena los dos. Sin `execv`, nunca a mitad de un gate.

Unitario: doble de `_head_skill_instalada` y de `_ejecutar`; sin procesos
(protocolo-tests M-49). El tercer candado retira lo de R1 en `barrido.py`.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
SCRIPTS = Path(HERE).parents[0]

import gate.queue as gate_cola  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

HEAD_A = "a" * 40
HEAD_B = "b" * 40


@lento('puente gate al binario real: cada op corre el relay de verdad')
@integracion
class FondoRecargaTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.project = str(base / "app")
        os.makedirs(self.project)
        self.gest = str(base / "gestion")
        os.makedirs(self.gest)
        config_local(self.project).write_text(
            'gestion = "%s"\ngate = "python3 -m unittest discover -s tests"\n'
            % self.gest)
        # El gate corre en un hijo: en el unitario el doble de `_ejecutar`
        # se invoca a través del seam que reemplaza al lanzador.
        self._hijo = mock.patch.object(
            gate_cola, "_correr_hijo",
            side_effect=lambda g, p: gate_cola._ejecutar(p))
        self._hijo.start()
        self.addCleanup(self._hijo.stop)
        self._despierta = mock.patch.object(gate_cola, "_despertar", lambda g: None)
        self._despierta.start()
        self.addCleanup(self._despierta.stop)

    def _preparar(self, cabeza):
        """Foto al importar = HEAD_A; `cabeza` es lo que lee `avanzar`."""
        for parche in (
                mock.patch.object(gate_cola, "_HEAD_SKILL_IMPORT", HEAD_A, create=True),
                mock.patch.object(gate_cola, "_head_skill_instalada",
                                  side_effect=lambda: cabeza[0], create=True),
                mock.patch.object(gate_cola.installation, "cambio_ajeno", return_value=False),
                mock.patch.object(umbrales, "gate_concurrencia_efectiva",
                                  return_value=1)):
            parche.start()
            self.addCleanup(parche.stop)

    def _correr(self, cambia_a=None):
        """Dos pedidos; `cambia_a` muta el HEAD desde dentro del primer gate."""
        for i in range(2):
            gate_cola.encolar(self.project, sha=str(i) * 40, tipo="entrega")
        cabeza = [HEAD_A]
        self._preparar(cabeza)

        def ejecutar(pedido):
            if cambia_a is not None:
                cabeza[0] = cambia_a
            return "ok", ""

        with mock.patch.object(gate_cola, "_ejecutar", side_effect=ejecutar):
            return gate_cola.avanzar(self.gest)

    def test_cambio_de_head_deja_el_segundo_pedido_en_la_cola(self):
        hechos = self._correr(cambia_a=HEAD_B)
        self.assertEqual([e for _, e in hechos], ["ok"])
        self.assertEqual([p["estado"] for p in gate_cola._leer(self.gest)],
                         ["ok", "encolado"])

    def test_mismo_head_drena_los_dos(self):
        hechos = self._correr()
        self.assertEqual([e for _, e in hechos], ["ok", "ok"])
        self.assertEqual([p["estado"] for p in gate_cola._leer(self.gest)],
                         ["ok", "ok"])

    def test_r1_de_barrido_ya_no_esta(self):
        fuente = script("barrido").read_text(encoding="utf-8")
        self.assertNotIn("_HEAD_SKILL_ARRANQUE", fuente)
        self.assertNotIn("_recargar_si_cambio_la_skill", fuente)


if __name__ == "__main__":
    unittest.main()
