"""AVISO-SE-REPITE: un recordatorio y un escalamiento, a lo sumo, por excepción.

Todo con dobles de `ruteo.enviar` y reloj inyectado parchando el tiempo que el
motor ya usa (`motor.time.time`): nadie duerme, nadie lanza procesos y ningún
buzón real se toca. Sin el fix, la base no recuerda ni escala y los casos fallan
por aserción (no por TypeError de un kwarg que la base no tiene).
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
from worktree import lines as lineas; from worktree import state as nucleo; from worktree import transition as transicion
from launcher import launch as lanzar

PID = "AVISO-SE-REPITE--PM-x--001"
SHA = "a" * 40
TOPE = 100


from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real

@integracion
class AvisoSeRepiteTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.project = base / "proj"
        (self.project / ".agent-relay").mkdir(parents=True)
        (self.project / ".agent-relay" / "proyecto.toml").write_text("motor = true\n", encoding="utf-8")
        self.entry = {"id": PID, "pm": "PM-x", "ticket": "AVISO-SE-REPITE",
                      "project": str(self.project), "linea": "L",
                      "prompt": str(base / "prompt.md")}
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        patch.object(motor, "despertar").start()
        patch("worktree.engine_register.aplica", return_value=False).start()
        patch("worktree.engine_reconcile.aplica", return_value=False).start()
        patch.object(umbrales, "leer", return_value={"gate_tope_s": TOPE}).start()
        self.enviados = []
        patch.object(ruteo, "enviar", side_effect=self._capturar).start()

    def _capturar(self, root, clase, remitente, texto, **kw):
        self.enviados.append((clase, remitente, texto, kw))

    def _avanzar(self, ahora):
        """Una pasada del motor con el reloj que ya usa, sin kwarg nuevo."""
        with patch.object(motor.time, "time", return_value=ahora):
            return motor.avanzar(self.root)

    def _recibo(self, **campos):
        datos = {"id": PID, "project": str(self.project), "status": "delivered",
                 "commit": SHA, **campos}
        ruta = nucleo.receipt(self.root, PID)
        ruta.parent.mkdir(parents=True, exist_ok=True)
        ruta.write_text(json.dumps(datos), encoding="utf-8")

    def _leer(self):
        return json.loads(nucleo.receipt(self.root, PID).read_text())

    def _falla(self, ahora, motivo="conflicto"):
        """Una pasada donde la regla integrar falla: nace la excepción."""
        with patch.object(lineas, "integrate", side_effect=ValueError(motivo)), \
                patch("worktree.engine_integrate._espera", return_value=False):
            return self._avanzar(ahora)

    def test_1_recuerda_una_vez_y_sin_repetir(self):
        self._recibo()
        self.assertTrue(self._falla(0))
        self.assertEqual(len(self.enviados), 1)
        cls, remitente, texto, kw = self.enviados[0]
        self.assertEqual((cls, remitente), ("tecnico", "motor"))
        self.assertTrue(texto.startswith("[encargo]"))
        self.assertEqual(self._leer().get("avisado_ts"), 0)

        self.assertFalse(self._avanzar(TOPE))
        self.assertEqual(len(self.enviados), 1, "el tope estricto aún no recuerda")

        self.assertTrue(self._falla(TOPE + 1))  # al vencer se reintenta: sigue el mismo fallo
        self.assertEqual(len(self.enviados), 2)
        self.assertEqual(self.enviados[1][2], texto, "el recordatorio es el mismo encargo")
        self.assertEqual(self._leer().get("recordado_ts"), TOPE + 1)

        self.assertFalse(self._avanzar(TOPE + 2))
        self.assertEqual(len(self.enviados), 2, "ninguna pasada posterior repite")

    def test_2_commit_nuevo_no_recuerda_lo_viejo(self):
        self._recibo()
        self._falla(0)
        self.assertEqual(self._leer()["excepcion"]["commit"], SHA)
        transicion.transicionar(self.root, PID, None, commit="b" * 40)
        with patch("worktree.engine_integrate.aplica", return_value=False):
            self.assertTrue(self._avanzar(TOPE + 10),
                            "el cambio de commit quita la excepción vieja")
        recibo = self._leer()
        for clave in ("excepcion", "avisado_ts", "recordado_ts", "escalado_ts"):
            self.assertNotIn(clave, recibo)
        self.assertEqual(len(self.enviados), 1, "sin excepción no se recuerda nada")

        self._falla(TOPE + 10, motivo="otro conflicto")
        self.assertEqual(len(self.enviados), 2)
        recibo = self._leer()
        self.assertEqual(recibo["excepcion"]["commit"], "b" * 40)
        self.assertEqual(recibo.get("avisado_ts"), TOPE + 10)
        self.assertNotIn("recordado_ts", recibo, "el ciclo arranca limpio con el commit nuevo")

    def test_3_escala_una_vez_al_po_con_objeto_y_head(self):
        self._recibo()
        self._falla(0)
        self._avanzar(TOPE + 1)
        self.assertEqual(len(self.enviados), 2)

        self.assertTrue(self._avanzar(2 * TOPE + 2))
        self.assertEqual(len(self.enviados), 3)
        cls, remitente, texto, kw = self.enviados[-1]
        self.assertEqual((cls, remitente), ("decision", "motor"))
        self.assertTrue(texto.startswith("[encargo]"))
        self.assertIn("sin acción del PM tras recordatorio", texto)
        self.assertEqual(kw["objeto"], PID)
        self.assertEqual(kw["head"], SHA)

        self.assertFalse(self._avanzar(2 * TOPE + 3))
        self.assertEqual(len(self.enviados), 3, "el escalamiento no se repite")

    def test_4_blocked_de_preparacion_es_encargo_tecnico(self):
        lanzar._notify_launch_error(self.root, dict(self.entry, status="blocked"),
                                    "preparación rechazada antes del CLI: boom.")
        self.assertEqual(len(self.enviados), 1)
        cls, _remitente, texto, kw = self.enviados[0]
        self.assertEqual(cls, "tecnico")
        self.assertTrue(texto.startswith("[encargo]"))
        self.assertIn("--retry", texto)
        self.assertIn("descartar", texto)
        self.assertEqual(kw["pm"], "PM-x")

    def test_5_inicio_incierto_sigue_siendo_bloqueo(self):
        lanzar._notify_launch_error(self.root, dict(self.entry, status="uncertain"),
                                    "inicio incierto, no reintentar automáticamente: boom")
        self.assertEqual(len(self.enviados), 1)
        cls, _remitente, texto, _kw = self.enviados[0]
        self.assertEqual(cls, "resultado")
        self.assertTrue(texto.startswith("[bloqueo]"))
        self.assertNotIn("--retry", texto)


if __name__ == "__main__":
    unittest.main()
