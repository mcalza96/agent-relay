"""AVISO-MOTOR-UNA-VEZ: un aviso por (pedido, regla, commit), sin despertar al PM
por una causa que el motor reintenta solo.

Reproduce el recibo real del 2026-11-30 (`ESTRUCTURA-TESTS-OBSERVE...`, regla
`registrar`, motivo «el SHA revisado…» de `register.py`, commit cambiando por
reubicaciones): antes, cada reubicación borraba la excepción y abría otro
`[encargo]` (16 en la reproducción); ahora el motivo queda en el recibo y el PM
solo recibe un aviso si la causa sigue igual tras el tope. Sin buzones ni
procesos reales: dobles de `ruteo.enviar` y reloj parchado.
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
from worktree import state as nucleo

PID = "ESTRUCTURA-TESTS-OBSERVE--PM-tests--20261130020747-18568"
SHA = "ae1afa53efaa13307203752cfaf3157028c41463"
MOTIVO_SHA = (
    "el SHA revisado no corresponde al head real del PR "
    f"Si main avanzó con conflicto, reubica el pedido {PID} en su worktree con "
    "`python3 /Users/mcalzadilla/.claude/skills/scrum-kanban-agents/scripts/relay.py "
    f"dev_worktree reubicar /Users/mcalzadilla/agent-relay-gestion/inbox --pedido {PID}`; "
    "si la fusión es limpia, no reubiques. Tras reubicar, el motor empuja y "
    "re-registra solo: no corras registrar-pr"
)
TOPE = 100


class AvisoMotorUnaVez(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        self.project = base / "proj"
        (self.project / ".agent-relay").mkdir(parents=True)
        (self.project / ".agent-relay" / "proyecto.toml").write_text("motor = true\n", encoding="utf-8")
        self.entry = {"id": PID, "pm": "PM-tests", "ticket": "ESTRUCTURA-TESTS-OBSERVE",
                      "project": str(self.project)}
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        patch.object(motor, "despertar").start()
        patch.object(motor, "encendido", return_value=True).start()
        patch("worktree.engine_reconcile.aplica", return_value=False).start()
        patch("worktree.engine_integrate.aplica", return_value=False).start()
        patch("worktree.engine_register.aplica", return_value=True).start()
        patch.object(umbrales, "leer", return_value={"gate_tope_s": TOPE}).start()
        self.enviados = []
        self.secuencia = [0]

        def enviar(root, clase, remitente, texto, **kw):
            self.secuencia[0] += 1
            self.enviados.append((clase, texto, kw))
            return f"M-{self.secuencia[0]}"

        patch.object(ruteo, "enviar", side_effect=enviar).start()
        self.ahora = [1000.0]
        patch.object(motor.time, "time", side_effect=lambda: self.ahora[0]).start()
        self._escribir(SHA)

    def _escribir(self, commit, **campos):
        datos = {"id": PID, "project": self.entry["project"], "status": "delivered",
                 "commit": commit, "pr": 826, "pr_head": commit,
                 "ticket": self.entry["ticket"], "pm": "PM-tests"}
        datos.update(campos)
        nucleo.receipt(self.root, PID).write_text(json.dumps(datos), encoding="utf-8")

    def _leer(self):
        return json.loads(nucleo.receipt(self.root, PID).read_text())

    def _pasada(self, motivo=MOTIVO_SHA, commit=None):
        if commit is not None:  # reubicación: cambia el commit del recibo
            datos = self._leer()
            datos["commit"] = datos["pr_head"] = commit
            nucleo.receipt(self.root, PID).write_text(json.dumps(datos), encoding="utf-8")

        def fallar(*args, **kwargs):
            raise ValueError(motivo)

        with patch("worktree.engine_register.avanzar", side_effect=fallar):
            return motor.avanzar(self.root)

    def test_secuencia_real_una_sola_vez_y_recordatorio_al_tope(self):
        # Conducta de main: sin el filtro, una reubicación = un [encargo].
        with patch.object(motor, "_es_reintentable", return_value=False):
            for i in range(16):
                self._pasada(commit=f"{i:040x}")
        antes = len(self.enviados)
        self.enviados.clear()

        # Misma secuencia con el cambio: ningún aviso al buzón.
        for i in range(16):
            self._pasada(commit=f"{100 + i:040x}")
        self.assertEqual(antes, 16)
        self.assertEqual(self.enviados, [])
        self.assertIn(MOTIVO_SHA, self._leer()["excepcion"]["motivo"])
        self.assertIn("avisado_ts", self._leer())

        # Vence el tope con la misma causa: un recordatorio, una vez.
        self.ahora[0] += TOPE + 1
        self._pasada()
        self.assertEqual(len(self.enviados), 1)
        clase, texto, _ = self.enviados[0]
        self.assertEqual(clase, "tecnico")
        self.assertIn("sigue igual tras el tope", texto)
        self.assertIn("el SHA revisado no corresponde al head real del PR", texto)

        # Otro tope: un escalamiento; después, silencio.
        self.ahora[0] += TOPE + 1
        self._pasada()
        self.assertEqual(len(self.enviados), 2)
        self.assertEqual(self.enviados[1][0], "decision")
        self.ahora[0] += TOPE + 1
        self._pasada()
        self.assertEqual(len(self.enviados), 2)

    def test_cambio_de_commit_o_regla_vuelve_a_avisar(self):
        motivo = "conflicto al integrar"
        self._pasada(motivo=motivo)
        self.assertEqual(len(self.enviados), 1)
        # La excepción se reescribe con otro texto: no reavisa.
        self._pasada(motivo=motivo + " (otro texto)")
        self.assertEqual(len(self.enviados), 1)
        # Commit nuevo: aviso nuevo.
        self._pasada(motivo=motivo, commit="1" * 40)
        self.assertEqual(len(self.enviados), 2)
        # Regla nueva: aviso nuevo.
        motor._excepcion(self.root, self.entry, self._leer(), "integrar", motivo)
        self.assertEqual(len(self.enviados), 3)
        self.assertEqual(self._leer()["excepcion"]["regla"], "integrar")

    def test_motivo_sha_no_escribe_al_buzon_antes_del_tope(self):
        self._pasada()
        self.assertEqual(self.enviados, [])
        recibo = self._leer()
        self.assertEqual(recibo["excepcion"]["regla"], "registrar")
        self.assertEqual(recibo["excepcion"]["commit"], SHA)
        self.assertIn("el SHA revisado no corresponde al head real del PR",
                      recibo["excepcion"]["motivo"])
        self.assertIn("avisado_ts", recibo)
        # Cambia el texto de la excepción y luego el commit: sigue sin buzón.
        self._pasada(motivo=MOTIVO_SHA + " (ruta del skill cambió)")
        self.assertEqual(self.enviados, [])
        self._pasada(commit="2" * 40)
        self.assertEqual(self.enviados, [])
        self.ahora[0] += TOPE + 1
        self._pasada()
        self.assertEqual(len(self.enviados), 1)

    def test_fail_closed_sin_marca_de_aviso(self):
        # Excepción vigente sin `avisado_ts`: no se sabe si ya se avisó.
        self._escribir(SHA, excepcion={"regla": "registrar", "motivo": "conflicto",
                                       "commit": SHA})
        motor._excepcion(self.root, self.entry, self._leer(), "registrar", "conflicto")
        self.assertEqual(len(self.enviados), 1)
        self.assertIn("avisado_ts", self._leer())
        # Con motivo reintentable, la marca va al recibo, no al buzón.
        self._escribir(SHA, excepcion={"regla": "registrar", "motivo": MOTIVO_SHA,
                                       "commit": SHA})
        motor._excepcion(self.root, self.entry, self._leer(), "registrar", MOTIVO_SHA)
        self.assertEqual(len(self.enviados), 1)
        self.assertIn("avisado_ts", self._leer())


if __name__ == "__main__":
    unittest.main()
