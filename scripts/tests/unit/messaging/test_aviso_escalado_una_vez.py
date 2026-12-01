#!/usr/bin/env python3
"""AVISO-ESCALADO-UNA-VEZ: una escalada por (hecho, objeto, head, buzón), leída o no.

Tres pasadas sobre buzones reales en un `TemporaryDirectory`: sin sleep, sin
subprocess real y sin red. El `[encargo]` del PM queda sin leer; el PO hace
ack entre pasadas. Sobre la base sin el fix los tres tests fallan por aserción
(no por error de import ni excepción).
"""
from __future__ import annotations

import datetime
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import messaging.mailbox as inbox
from messaging import store

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 12, 1, 12, 0, tzinfo=TZ)
HEAD_A = "aaa1111bbbb"
HEAD_B = "bbb2222cccc"
PM = "PM-urgencias"
CABECERA = "| Id | From | Sent | Message | Read |\n|---|---|---|---|---|\n"


class EscaladoUnaVez(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="aviso-una-vez-")
        self.addCleanup(tmp.cleanup)
        self.gestion = Path(tmp.name) / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / ".sesiones").mkdir()
        for buz in ("PO", PM, "check"):
            (self.root / f"{buz}.md").write_text(
                f"[Inbox {buz}]\n\n{CABECERA}", encoding="utf-8")
        (self.root / inbox.ESTADO_CHECK).write_text(json.dumps({}), encoding="utf-8")
        suelto = mock.patch("core.projects.suelto", return_value=None)
        suelto.start()
        self.addCleanup(suelto.stop)
        self.estado = {}
        self.minutos = 6

    def pasada(self, head):
        texto = (f"espera: PR #168 (T-168) registrado hace {self.minutos} min sin merge. "
                 f"Accion: avisa a tecnica para que revise y mergee (el PO no mergea)")
        items = [(texto, "PR #168")]
        rutas = [{"clave": "PR #168", "pm": PM, "objeto": "repo#168",
                  "head": head, "categoria": "sin-merge"}]
        with mock.patch("board.pending.oportunidades_items",
                        return_value=(items, [], [], rutas)), \
             mock.patch("messaging.opportunities._minutos", return_value=45.0), \
             mock.patch("messaging.store.now", return_value=HOY.strftime(inbox.FMT)):
            return inbox.oportunidades(str(self.root), str(self.gestion), HOY,
                                       None, self.estado, [], {}, [], ("", ""))

    def escalados(self):
        return [m for m in store.messages(str(self.root), "PO")
                if "oportunidad escalada" in m.text]

    def ack_po(self):
        store.ack(str(self.root), "PO", [m.id for m in self.escalados()])

    def test_tres_pasadas_con_ack_del_po_dan_una_escalada(self):
        self.pasada(HEAD_A)
        self.assertEqual(len(self.escalados()), 1)
        self.ack_po()
        self.minutos = 7
        self.pasada(HEAD_A)
        self.minutos = 12
        self.pasada(HEAD_A)
        self.assertEqual(len(self.escalados()), 1)

    def test_head_nuevo_da_una_escalada_nueva_y_no_otra_igual(self):
        self.pasada(HEAD_A)
        self.ack_po()
        self.minutos = 7
        self.pasada(HEAD_B)
        self.ack_po()
        self.assertEqual(len(self.escalados()), 2)
        self.assertEqual(len([m for m in self.escalados()
                              if f"[PR #168:{HEAD_B}]" in m.text]), 1)
        self.minutos = 12
        self.pasada(HEAD_B)
        self.assertEqual(len(self.escalados()), 2)

    def test_texto_de_la_oportunidad_sin_tiempo_transcurrido(self):
        self.pasada(HEAD_A)
        avisos = [m for m in store.messages(str(self.root), "PO")
                  if "PR #168" in m.text]
        self.assertTrue(avisos)
        self.assertFalse(any("hace" in m.text or " min" in m.text for m in avisos))


if __name__ == "__main__":
    unittest.main()
