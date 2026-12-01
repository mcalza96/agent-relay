"""MOTOR-AVISO-ACTUAL: el recordatorio y el escalamiento del motor dicen lo de ahora.

El 2026-11-30 el motor recordaba y escalaba el motivo guardado en la excepción
(«el SHA revisado no corresponde…») aunque la causa ya no existiera (#869, #878,
#879). Al vencer el tope, el motor reintenta la pasada: si ya no falla, borra la
excepción sin avisar; si sigue fallando, avisa con el motivo recién visto.

Todo con dobles de `ruteo.enviar` y reloj parchado: sin procesos ni buzones reales.
Sin el fix, los casos fallan por aserción.
"""
from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import worktree.engine as motor
import messaging.routing as ruteo
import core.thresholds as umbrales
from worktree import lines as lineas; from worktree import state as nucleo

PID = "MOTOR-AVISO-ACTUAL--PM-x--20261130150000-1"
SHA = "a" * 40
TOPE = 100


class MotorReintentaAntesDeRecordar(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.project = base / "proj"
        (self.project / ".agent-relay").mkdir(parents=True)
        (self.project / ".agent-relay" / "proyecto.toml").write_text("motor = true\n", encoding="utf-8")
        self.entry = {"id": PID, "pm": "PM-x", "ticket": "MOTOR-AVISO-ACTUAL",
                      "project": str(self.project), "linea": "L",
                      "prompt": str(base / "prompt.md")}
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        patch.object(motor, "despertar").start()
        patch("worktree.engine_register.aplica", return_value=False).start()
        patch("worktree.engine_reconcile.aplica", return_value=False).start()
        patch.object(umbrales, "leer", return_value={"gate_tope_s": TOPE}).start()
        self.enviados = []
        patch.object(ruteo, "enviar",
                     side_effect=lambda root, clase, rem, texto, **kw:
                     self.enviados.append((clase, texto))).start()
        datos = {"id": PID, "project": str(self.project), "status": "delivered", "commit": SHA}
        ruta = nucleo.receipt(self.root, PID)
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(json.dumps(datos), encoding="utf-8")

    def _pasada(self, ahora, motivo=None):
        efecto = ValueError(motivo) if motivo else None
        with patch.object(motor.time, "time", return_value=ahora), \
                patch.object(lineas, "integrate", side_effect=efecto), \
                patch("worktree.engine_integrate._espera", return_value=False):
            return motor.avanzar(self.root)

    def _leer(self):
        return json.loads(nucleo.receipt(self.root, PID).read_text())

    def test_causa_resuelta_no_recuerda_y_borra_la_excepcion(self):
        self._pasada(0, "el SHA revisado no corresponde al head real del PR")
        self.assertEqual(len(self.enviados), 1)
        with patch("worktree.engine_integrate.aplica", return_value=False):
            self.assertTrue(self._pasada(TOPE + 1))
        self.assertEqual(len(self.enviados), 1, "sin causa vigente no hay recordatorio")
        recibo = self._leer()
        for clave in ("excepcion", "avisado_ts", "recordado_ts", "escalado_ts"):
            self.assertNotIn(clave, recibo)

    def test_recordatorio_lleva_el_motivo_de_ahora(self):
        self._pasada(0, "motivo viejo")
        self._pasada(TOPE + 1, "motivo nuevo")
        self.assertEqual(len(self.enviados), 2)
        self.assertIn("motivo nuevo", self.enviados[1][1])
        self.assertNotIn("motivo viejo", self.enviados[1][1])

    def test_escalamiento_lleva_el_motivo_de_ahora(self):
        self._pasada(0, "motivo viejo")
        self._pasada(TOPE + 1, "motivo viejo")
        self._pasada(2 * TOPE + 2, "motivo nuevo")
        self.assertEqual(len(self.enviados), 3)
        clase, texto = self.enviados[-1]
        self.assertEqual(clase, "decision")
        self.assertIn("sin acción del PM tras recordatorio", texto)
        self.assertIn("motivo nuevo", texto)


if __name__ == "__main__":
    unittest.main()
