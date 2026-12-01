#!/usr/bin/env python3
"""HITOS-DECLARADOS: los 4 candados del ticket, más las condiciones iniciales.

Un ticket espera condiciones declaradas en la celda de `depende:`; el único
punto de evaluación sigue siendo `lanzables`. Sin reloj ni proceso nuevo.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.consumer as consumidor  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import core.projects as proyectos  # noqa: E402
import cli.relay as relay  # noqa: E402

CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n" \
           "|---|---|---|---|---|---|---|\n"


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        self.status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        self.filas([])
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)

    def filas(self, filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    def fila(self, ticket, dep="-", state="pending"):
        return (f"| {ticket} algo | pm/a | {dep} | {state} | - | - | "
                "2026-11-27 12:00 |\n")

    def ticket(self, ticket, archivo="scripts/a.py"):
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(f"# {ticket}\n\n## Files\n\n- `{archivo}`\n")

    def por(self, ticket):
        return {r["ticket"]: r for r in inbox.lanzables(self.gestion)}[ticket]

    def motivo(self, ticket):
        return self.por(ticket)["motivo"]


class CandadosTest(Base):
    def test_1_merge_abierta_bloquea_y_mergeada_destraba_sin_editar_status(self):
        self.filas([self.fila("QQ-A", dep="espera: merge:#561")])
        self.ticket("QQ-A")
        self.assertEqual(self.motivo("QQ-A"), "espera: merge:#561")
        # La PR se mergea: recibo local closed con pr, sin tocar la fila.
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "QQ-Z.delivery"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": "p1", "status": "closed", "pr": 561}, f)
        self.assertIsNone(self.motivo("QQ-A"))

    def test_2_condicion_invalida_es_espera_visible_nunca_lanzable(self):
        self.filas([self.fila("QQ-A", dep="espera: merge:561")])
        self.ticket("QQ-A")
        self.assertEqual(self.motivo("QQ-A"), "espera: condición inválida merge:561")

    def test_3_aviso_unico_al_cumplirse_con_marca_durable(self):
        self.filas([self.fila("QQ-A", dep="espera: decision:M-123; "
                                             "al-cumplirse: avisar:claude")])
        self.ticket("QQ-A")
        self.assertEqual(self.motivo("QQ-A"), "espera: decision:M-123")
        os.makedirs(os.path.join(self.gestion, "decisiones"), exist_ok=True)
        with open(os.path.join(self.gestion, "decisiones", "M-123.md"), "w",
                  encoding="utf-8") as f:
            f.write("id: M-123\nestado: cumplida\n")
        fila = self.por("QQ-A")
        self.assertIsNone(fila["motivo"])
        self.assertEqual(fila["avisar"], "avisar:claude")
        self.assertEqual(fila["cumplidas"], ["decision:M-123"])
        enviados = []
        with mock.patch.object(inbox, "send",
                               side_effect=lambda root, to, sender, text:
                               enviados.append((to, sender, text)) or "M-1"):
            for _ in range(3):  # reevaluaciones: una sola marca durable
                lanzables._avisar_cumplidas(self.root, fila)
        self.assertEqual(len(enviados), 1)
        self.assertEqual(enviados[0][0], "claude")
        self.assertIn("[encargo]", enviados[0][2])
        self.assertIn("QQ-A", enviados[0][2])
        self.assertIn("decision:M-123", enviados[0][2])
        marca = os.path.join(self.root, ".lanzar", "hitos-avisados.json")
        with open(marca, encoding="utf-8") as f:
            self.assertEqual(list(json.load(f)), ["QQ-A:decision:M-123"])

    def test_4_cerrados_patron_solo_cuando_todos_closed(self):
        self.filas([self.fila("ESTRUCTURA-A"),
                    self.fila("ESTRUCTURA-B", state="closed"),
                    self.fila("QQ-C", dep="espera: cerrados:ESTRUCTURA-*")])
        self.ticket("QQ-C")
        self.assertEqual(self.motivo("QQ-C"), "espera: cerrados:ESTRUCTURA-*")
        self.filas([self.fila("ESTRUCTURA-A", state="closed"),
                    self.fila("ESTRUCTURA-B", state="closed"),
                    self.fila("QQ-C", dep="espera: cerrados:ESTRUCTURA-*")])
        self.assertIsNone(self.motivo("QQ-C"))


class CondicionesTest(Base):
    def test_depende_sigue_igual_en_la_misma_celda(self):
        self.filas([self.fila("QQ-A", dep="depende: QQ-B; espera: decision:M-9"),
                    self.fila("QQ-B")])
        self.ticket("QQ-A")
        self.assertEqual(self.motivo("QQ-A"), "dependencia abierta: QQ-B")
        self.assertEqual(lanzables._deps_fila(
            ["", "", "depende: QQ-B; espera: decision:M-9; al-cumplirse: avisar:claude"],
            "QQ-A"), ["QQ-B"])

    def test_linea_verde_con_la_evidencia_del_head_de_la_linea(self):
        self.filas([self.fila("QQ-A", dep="espera: linea-verde:l-b")])
        self.ticket("QQ-A")
        with mock.patch.object(lanzables, "_linea_verde", return_value=False):
            self.assertEqual(self.motivo("QQ-A"), "espera: linea-verde:l-b")
        with mock.patch.object(lanzables, "_linea_verde", return_value=True):
            self.assertIsNone(self.motivo("QQ-A"))

    def test_hora_con_la_proxima_pasada_del_lanzador(self):
        self.filas([self.fila("QQ-A", dep="espera: hora:11:30")])
        self.ticket("QQ-A")
        with mock.patch.object(lanzables, "_hora_local",
                               return_value=datetime.datetime(2026, 11, 28, 11, 0)):
            self.assertEqual(self.motivo("QQ-A"), "espera: hora:11:30")
        with mock.patch.object(lanzables, "_hora_local",
                               return_value=datetime.datetime(2026, 11, 28, 11, 30)):
            self.assertIsNone(self.motivo("QQ-A"))

    def test_hora_se_ancla_al_dia_y_tras_medianoche_vuelve_a_pendiente(self):
        self.filas([self.fila("QQ-A", dep="espera: hora:23:00")])
        self.ticket("QQ-A")
        with mock.patch.object(lanzables, "_hora_local",
                               return_value=datetime.datetime(2026, 11, 28, 23, 0)):
            self.assertIsNone(self.motivo("QQ-A"))
        with mock.patch.object(lanzables, "_hora_local",
                               return_value=datetime.datetime(2026, 11, 29, 0, 30)):
            self.assertEqual(self.motivo("QQ-A"), "espera: hora:23:00")

    def test_lanzador_pide_el_aviso_y_la_reevaluacion_no_lo_duplica(self):
        self.filas([self.fila("QQ-A", dep="espera: decision:M-123; "
                                             "al-cumplirse: avisar:claude")])
        self.ticket("QQ-A")
        os.makedirs(os.path.join(self.gestion, "decisiones"), exist_ok=True)
        with open(os.path.join(self.gestion, "decisiones", "M-123.md"), "w",
                  encoding="utf-8") as f:
            f.write("id: M-123\nestado: cumplida\n")
        enviados = []
        with mock.patch.object(inbox, "send",
                               side_effect=lambda root, to, sender, text:
                               enviados.append((to, sender, text)) or "M-1"):
            for _ in range(2):  # dos pasadas del lanzador
                inbox.lanzables(self.gestion, avisar=True)
        self.assertEqual(len(enviados), 1)
        self.assertIn("[encargo] QQ-A", enviados[0][2])

    def test_reevaluacion_pasa_por_el_consumidor_que_ya_existe(self):
        # merge, gate terminado y decisión registrada despiertan al lanzador
        # con `consumidor.asegurar`; no hay reloj ni proceso nuevo.
        # CORTE-CAPAS-CORE: `invoca_consumidor` bajó a capa 0; se dobla allí.
        with mock.patch.object(consumidor, "invoca_consumidor", return_value=["cmd"]), \
             mock.patch.object(consumidor, "asegurar") as asegurar:
            proyectos.suelto("lanzar", self.root, lanzar=lambda *a, **k: None)
        self.assertEqual(asegurar.call_args[0][0], "lanzar")
        self.assertEqual(asegurar.call_args[0][1], self.root)


if __name__ == "__main__":
    unittest.main()
