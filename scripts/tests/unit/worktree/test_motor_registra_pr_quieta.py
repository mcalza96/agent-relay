"""MOTOR-REGISTRA-PR-QUIETA: una PR por pedido entregada y quieta se re-registra.

El recibo del incidente #936 trae `pr`, `commit` distinto de `pr_head` y ninguna
marca (reubicada, excepción o espera): `engine_register.aplica` lo descartaba.
Los dobles son los de `test_motor_registrar`; sin red ni git real (protocolo M-49).
"""
from __future__ import annotations

import contextlib
import json
import unittest
from datetime import datetime, timedelta
from pathlib import Path
from unittest.mock import patch

import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from worktree import state as nucleo  # noqa: E402
from unit.cli.test_motor_pr_por_pedido import _MotorFixture  # noqa: E402
from unit.worktree.test_motor_registrar import HEAD, PID, SHA, TREE  # noqa: E402

PR = 17


class RegistraPrQuietaTest(_MotorFixture, unittest.TestCase):
    """Criterio 1: el recibo tipo #936 se re-registra en una sola pasada."""

    def _sin_linea(self):
        self.entry.pop("linea", None)
        self.entry["branch"] = f"dev/{PID}"

    def _identidad(self, sha=HEAD):
        return {"pr": PR, "pr_repo": "owner/app", "pr_branch": f"dev/{PID}",
                "pr_head": sha, "pr_title": "T-1"}

    def _recibo_pedido(self, **campos):
        self._sin_linea()
        self._recibo(pr=PR, pr_head=HEAD, commit=SHA, linea=None,
                     pr_repo="owner/app", pr_branch=f"dev/{PID}", **campos)
        self.github = [self._pr_abierta(numero=PR, sha=HEAD)]

    @contextlib.contextmanager
    def _motor(self):
        """Dobles del motor: sin red, sin git real y sin observación de GitHub."""
        with self._parches(), \
                patch.object(pr_watch, "pull_identity",
                             side_effect=lambda *a, **k: self._identidad()), \
                patch.object(pr_watch, "_pulls_de_entrega", return_value=[]):
            yield

    def test_recibo_tipo_936_se_registra_en_una_pasada(self):
        self._recibo_pedido()
        with self._motor():
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(self.registros, [(PID, PR, HEAD, False)])
        self.assertEqual(self._leer()["pr_head"], HEAD)
        self.assertNotIn("excepcion", self._leer())
        self.assertNotIn("espera", self._leer())

    def test_segunda_pasada_no_registra_otra_vez(self):
        self._recibo_pedido()
        with self._motor():
            self.assertTrue(motor.avanzar(self.root))
            self.assertFalse(motor.avanzar(self.root))
        self.assertEqual(len(self.registros), 1)

    def test_no_usa_el_commit_del_recibo_como_head(self):
        self._recibo_pedido()
        with self._motor():
            motor.avanzar(self.root)
        self.assertEqual(len(self.registros), 1)
        self.assertNotEqual(self.registros[0][2], SHA)
        self.assertEqual(self.registros[0][2], HEAD)

    def _fila_gate(self, *, cuando, resultado="ok", tree=TREE):
        fila = {"inicio": cuando.isoformat(timespec="seconds"),
                "proyecto": "app", "ticket": "T-1", "pr": PR,
                "sha": HEAD, "tree": tree, "resultado": resultado,
                "tests": {"corridos": 3, "fallidos": 0}}
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        with ruta.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila) + "\n")

    def test_gate_vigente_no_se_toca(self):
        self._recibo_pedido()
        self._fila_gate(cuando=datetime.now().astimezone())
        with self._motor():
            self.assertFalse(motor.avanzar(self.root))
        self.assertEqual(self.registros, [])

    def test_excepcion_del_pm_no_se_toca(self):
        self._recibo_pedido(excepcion={"regla": "registrar", "motivo": "a", "commit": SHA})
        with self._motor():
            self.assertFalse(motor.avanzar(self.root))
        self.assertEqual(self.registros, [])

    def test_espera_vigente_no_se_toca(self):
        ahora = datetime.now().astimezone()
        self._recibo_pedido(espera={"regla": "registrar", "motivo": "lote",
                                    "commit": SHA, "tipo": "transitorio",
                                    "desde": ahora.timestamp(),
                                    "proximo": ahora.timestamp() + 600})
        with self._motor():
            self.assertFalse(motor.avanzar(self.root))
        self.assertEqual(self.registros, [])

    def test_gate_vencido_se_registra(self):
        self._recibo_pedido()
        viejo = datetime.now().astimezone() - timedelta(seconds=1800)
        self._fila_gate(cuando=viejo, tree="otro-arbol")
        with self._motor(), patch.object(umbrales, "leer",
                                         return_value={"gate_tope_s": 900}):
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(self.registros, [(PID, PR, HEAD, False)])

    def test_pr_de_linea_sigue_su_regla(self):
        self._recibo(linea_integrada=HEAD)
        with self._parches():
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(self.registros, [(PID, PR, HEAD, True)])
        self.assertEqual(self.pushes, [("push", "origin", "pm/n")])


if __name__ == "__main__":
    unittest.main()
