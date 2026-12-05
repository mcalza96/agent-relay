"""RECIBO-HUERFANO-SE-RETIRA: sin commit, sin sesión y con pedido nuevo, se retira.

Candado: si falta UNA condición el recibo no se toca; el retiro es una
transición a `superseded` (no un borrado). Lo hace el barrido, UNA vez por
pasada: `lanzables` es solo lectura y nunca mueve un recibo.
"""
import contextlib
import json
import os
import tempfile
import unittest

from integracion import integracion  # noqa: E402  # RUST-52
import worktree_fixture  # noqa: E402  # RUST-52
from unittest import mock

import sweep.sweep as barrido  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
from messaging import store as estado  # noqa: E402
from worktree import state as nucleo  # noqa: E402

CAB = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
       "|---|---|---|---|---|---|---|\n")
TICKET = "REC-HUERFANO"
VIEJO = "REC-HUERFANO--PM-x--20261130170000-1"
NUEVO = "REC-HUERFANO--PM-x--20261130171000-2"


class Puerto:
    """Prueba de vida del barrido, sin adapter real."""

    def __init__(self, activas):
        self.activas_devueltas = activas

    def activas(self, root, entries):
        return list(self.activas_devueltas)


class ReciboHuerfanoTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.gestion, "epic-x", "tickets"))
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-x": {"id": "ses-x"}}, f)
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write(CAB + f"| {TICKET} algo | pm/x | - | pending | - | - | 2026-11-30 |\n")
        with open(os.path.join(self.gestion, "epic-x", "tickets", TICKET + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(f"# {TICKET}\n\n## Files\n\n- `scripts/rec.py`\n")
        self.log = [
            {"id": VIEJO, "ticket": TICKET, "pm": "PM-x", "session": "ses-vieja",
             "ts": "2026-11-30T17:00:00-03:00"},
            {"id": NUEVO, "ticket": TICKET, "pm": "PM-x", "session": "ses-nueva",
             "ts": "2026-11-30T17:10:00-03:00"},
        ]
        self._escribir_log()
        self._recibo(VIEJO, {"id": VIEJO, "ticket": TICKET, "status": "en_gate"})
        self._recibo(NUEVO, {"id": NUEVO, "ticket": TICKET, "status": "encolado"})

    def _ruta(self, pid):
        return os.path.join(self.root, ".lanzar", pid + ".delivery")

    def _escribir_log(self):
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            for registro in self.log:
                f.write(json.dumps(registro) + "\n")

    def _recibo(self, pid, datos):
        with open(self._ruta(pid), "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def _leer(self, pid):
        with open(self._ruta(pid), encoding="utf-8") as f:
            return json.load(f)

    def _pasada_barrido(self, espiar=None):
        """Una pasada real de `_barrer`, sin etapas ajenas al retiro."""
        lanzar = nucleo.lanzar_modulo()
        parches = [
            mock.patch.object(barrido, "_sincronizar_skill", return_value=[]),
            mock.patch.object(barrido, "verificar_harnesses", return_value=[]),
            mock.patch.object(barrido.motor, "despertar"),
            mock.patch.object(barrido, "_avisar_restos", return_value=[]),
            mock.patch.object(barrido, "_commitear_pendiente", return_value=[]),
            mock.patch.object(barrido, "check_y_archivar", return_value=[]),
            mock.patch.object(lanzar, "puerto_de_sesion", return_value=Puerto([])),
        ]
        if espiar is not None:
            parches.append(mock.patch.object(estado, "retirar_huerfanos", espiar))
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            return barrido._barrer(os.path.join(self.gestion, "app"), self.root)

    def test_en_gate_sin_commit_sin_sesion_y_con_pedido_nuevo_pasa_a_superseded(self):
        self.assertEqual(estado.retirar_huerfanos(self.root, puerto=Puerto([])), [VIEJO])
        viejo = self._leer(VIEJO)
        self.assertEqual(viejo["status"], "superseded")
        self.assertEqual(viejo["superseded_by"], NUEVO)
        self.assertEqual(viejo["motivo"], f"recibo huérfano: pedido {NUEVO}")
        self.assertEqual(self._leer(NUEVO)["status"], "encolado")
        self.assertTrue(os.path.exists(self._ruta(VIEJO)))  # nada se borra de disco
        self.assertEqual(estado.estado_recibo(self.root, {"id": VIEJO}), "superseded")

    def test_con_commit_no_se_toca(self):
        datos = self._leer(VIEJO)
        datos["commit"] = "a" * 40
        self._recibo(VIEJO, datos)
        self.assertEqual(estado.retirar_huerfanos(self.root, puerto=Puerto([])), [])
        self.assertEqual(self._leer(VIEJO)["status"], "en_gate")
        self.assertNotIn("motivo", self._leer(VIEJO))

    def test_con_sesion_viva_no_se_toca(self):
        self.assertEqual(estado.retirar_huerfanos(
            self.root, puerto=Puerto([{"id": VIEJO}])), [])
        self.assertEqual(self._leer(VIEJO)["status"], "en_gate")
        self.assertNotIn("motivo", self._leer(VIEJO))

    def test_sin_pedido_nuevo_no_se_toca(self):
        self.log = [self.log[0]]
        self._escribir_log()
        os.unlink(self._ruta(NUEVO))
        self.assertEqual(estado.retirar_huerfanos(self.root, puerto=Puerto([])), [])
        self.assertEqual(self._leer(VIEJO)["status"], "en_gate")
        self.assertNotIn("motivo", self._leer(VIEJO))

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_lanzables_es_solo_lectura_y_no_retira(self):
        antes = (self._leer(VIEJO), self._leer(NUEVO))
        with mock.patch.object(estado, "retirar_huerfanos",
                               side_effect=AssertionError("el lector no debe retirar")):
            lanzables.lanzables(self.gestion)
        self.assertEqual((self._leer(VIEJO), self._leer(NUEVO)), antes)
        self.assertEqual(self._leer(VIEJO)["status"], "en_gate")
        self.assertNotIn("motivo", self._leer(VIEJO))

    def test_el_barrido_retira_una_sola_vez_por_pasada(self):
        espiar = mock.Mock(wraps=estado.retirar_huerfanos)
        self._pasada_barrido(espiar=espiar)
        self.assertEqual(espiar.call_count, 1)
        self.assertEqual(espiar.call_args.args, (self.root,))
        self.assertEqual(self._leer(VIEJO)["status"], "superseded")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_lanzables_ya_no_cuenta_el_recibo_retirado_como_vivo(self):
        self.assertEqual(inbox.pedido_abierto(self.root, TICKET), VIEJO)
        self._pasada_barrido()  # el retiro ocurre en la pasada del barrido
        os.unlink(self._ruta(NUEVO))  # el pedido nuevo sigue en la cola, sin recibo
        with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), "w", encoding="utf-8") as f:
            f.write("ses-nueva\n")  # el nuevo ya terminó: solo cuenta el huérfano retirado
        filas = lanzables.lanzables(self.gestion)
        fila = next(f for f in filas if f["ticket"] == TICKET)
        self.assertNotIn(VIEJO, str(fila["motivo"]))
        self.assertIsNone(inbox.pedido_abierto(self.root, TICKET))


if __name__ == "__main__":
    unittest.main()
