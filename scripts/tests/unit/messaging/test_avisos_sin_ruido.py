#!/usr/bin/env python3
"""AVISOS-SIN-RUIDO: tres avisos de más, tres tests rojos sin el fix.

1. Ticket quieto con PR firmada en cola de merge: cero envíos (M-6343..M-6351).
2. Dos corridas seguidas del mismo ticket/clase: un solo mensaje (M-6348/M-6349).
3. Camino de eventos del reloj: el check corre por la única vía y se anota.

Sin red, sin subprocess y sin dormir: dobles, reloj simulado y buzones temporales.
"""
import datetime
import json
import os
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

import board.archive as archivar  # noqa: E402
import core.projects as proyectos  # noqa: E402
import launcher.background_cost as costo_fondo  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.state_notices as estado_avisos  # noqa: E402
import messaging.watch as watch  # noqa: E402
import sweep.sweep as barrido  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
from core import records as core_records  # noqa: E402

TICKET = "AVISOS-SIN-RUIDO"
OTRO = "OTRO-TICKET"
TITLE = "reported 2026-12-03"
HOY = datetime.datetime(2026, 12, 3, 19, 0, tzinfo=datetime.timezone.utc)
SHA = "a" * 40


class Base(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = os.path.join(temporal.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        self.repo = os.path.join(temporal.name, "repo")
        os.makedirs(self.root)
        os.makedirs(self.root + "/.lanzar")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "epic-x"))
        os.makedirs(os.path.join(self.repo, ".git"))
        with open(os.path.join(self.gestion, "epic-x", "STATUS.md"), "w"):
            pass
        suelto = mock.patch.object(proyectos, "suelto")
        suelto.start()
        self.addCleanup(suelto.stop)

    def celdas(self):
        return ["", TITLE, "—", TITLE, "—", f"epic-x/tickets/{TICKET}.md"]

    def estado(self, ticket=TICKET):
        return {"vigilancia": {ticket: {
            "epic": "epic-x", "hash": "|".join(self.celdas()),
            "visto": (HOY - datetime.timedelta(minutes=61)).timestamp(),
            "po": False, "tecnica": False}},
            "avisados": {}}

    def pasada(self, estado, ticket=TICKET):
        return watch._vigilancia(self.root, self.gestion, HOY, estado,
                                 [("epic-x", ticket, self.celdas())])

    def po(self):
        return [m for m in inbox.messages(self.root, "PO") if "quieto" in m.text]

    def cola(self, **cambios):
        fila = {"id": "G-1", "tipo": "merge", "estado": "encolado", "ticket": TICKET,
                "pr": 1030, "etapa": "merge", "encolado_ts": HOY.timestamp()}
        fila.update(cambios)
        with open(os.path.join(self.gestion, ".sesiones", "gate-cola.jsonl"),
                  "a", encoding="utf-8") as f:
            f.write(json.dumps(fila) + "\n")

    def recibo(self, **cambios):
        datos = {"id": TICKET + "--PM-x--1", "ticket": TICKET, "status": "delivered",
                 "merge_auto": {"estado": "merge-encolado"}, "commit": SHA}
        datos.update(cambios)
        with open(os.path.join(self.root, ".lanzar", datos["id"] + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)


class quieto_con_pr_en_cola(Base):
    def test_gate_merge_vivo_callada_y_sin_gate_aviso(self):
        self.cola()
        self.assertEqual(self.pasada(self.estado())[1], [])
        self.assertEqual(self.po(), [])
        os.remove(os.path.join(self.gestion, ".sesiones", "gate-cola.jsonl"))
        self.assertTrue(any(f.startswith("PO:") for f in self.pasada(self.estado())[1]))
        self.assertEqual(len(self.po()), 1)

    def test_recibo_merge_encolado_callada(self):
        self.recibo()
        self.assertEqual(self.pasada(self.estado())[1], [])
        self.assertEqual(self.po(), [])


class aviso_no_se_repite(Base):
    def test_dos_corridas_seguidas_dejan_un_solo_mensaje(self):
        # Cada corrida carga su propio estado: dos procesos, no un dict compartido.
        self.pasada(self.estado())
        self.pasada(self.estado())
        mensajes = self.po()
        self.assertEqual(len(mensajes), 1)
        ruta = os.path.join(self.root, ".hechos.jsonl")
        filas = ([json.loads(l) for l in Path(ruta).read_text(encoding="utf-8").splitlines() if l.strip()]
                 if os.path.isfile(ruta) else [])
        self.assertEqual(len([f for f in filas
                              if f.get("objeto") == TICKET and f.get("buzon") == "PO"]), 1)


class reloj_del_evento(Base):
    def setUp(self):
        super().setUp()
        registro = [{"repo": self.repo, "gestion": self.gestion}]
        registro_patch = mock.patch.object(proyectos, "lista", return_value=registro)
        registro_patch.start()
        self.addCleanup(registro_patch.stop)

    def _evento(self, marca_hace_s):
        marca = estado_avisos.marca_check(self.root)
        with open(marca, "w"):
            pass
        ahora = time.time()
        os.utime(marca, (ahora - marca_hace_s, ahora - marca_hace_s))

    def test_el_evento_ruta_por_la_unica_via_y_anota_check(self):
        self._evento(400)  # > cadencia, < 3*cadencia: el vigía no debe avisar
        real = barrido.check_y_archivar
        with (mock.patch.object(barrido, "check_y_archivar",
                                side_effect=lambda *a, **k: real(*a, **k)) as via,
              mock.patch.object(inbox, "main", return_value=0) as check,
              mock.patch.object(archivar, "archive", return_value=[]),
              mock.patch.object(barrido, "marcar_barrido"),
              mock.patch.object(barrido.wake_nucleo, "log"),
              mock.patch.object(despertar, "_despertar", return_value=(0, "despertado")),
              mock.patch.object(costo_fondo, "anotar") as anotar):
            despertar.despertar(self.root, "PM-x")
        via.assert_called_once_with(self.repo, self.root)
        check.assert_called_once_with(["check", self.root, "--sin-barrido"])
        self.assertTrue(any(llamada.args[0] == "check" for llamada in anotar.call_args_list))
        self.assertNotIn("reloj del check parado",
                         " ".join(m.text for m in inbox.messages(self.root, "PO")))


if __name__ == "__main__":
    unittest.main()
