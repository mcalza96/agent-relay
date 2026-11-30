"""DREAM-PMPO: medir PM y PO con datos existentes, sin sesiones vivas.

Fuentes del fixture (nunca el buzón real): buzón de juguete (<tmp>/inbox,
vivo + archivo), `.wakes.log` y `.sesiones/gates.jsonl` del fixture. Cada
métrica tiene positivo y negativo; sin `pmpo` todos mueren (AttributeError).
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = os.path.join(HERE, "..", "..")
import dream  # noqa: E402
import inbox as inbox_mod  # noqa: E402
from core.paths import ruta_vieja  # noqa: E402


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "g")
        os.makedirs(os.path.join(self.gestion, "inbox"))
        os.makedirs(os.path.join(self.gestion, ".sesiones"))

    def tearDown(self):
        self.tmp.cleanup()

    @property
    def root(self):
        return os.path.join(self.gestion, "inbox")

    def send(self, to, sender, text, when):
        return inbox_mod.send(self.root, to, sender, text, when, clase="estado")

    def ack(self, to, when, *ids):
        return inbox_mod.ack(self.root, to, list(ids), when)

    def gates(self, filas):
        with open(os.path.join(self.gestion, ".sesiones", "gates.jsonl"),
                  "a", encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def wakes(self, lineas):
        with open(os.path.join(self.root, ".wakes.log"), "a",
                  encoding="utf-8") as f:
            for linea in lineas:
                f.write(linea + "\n")

    def archivar_buzon(self, buzon, filas):
        base = os.path.join(self.root, "archivo")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, f"{buzon}-2026-10.md"), "w",
                  encoding="utf-8") as f:
            f.write(f"# Inbox of {buzon}\n\n"
                    "| Id | From | Sent | Message | Read |\n"
                    "|---|---|---|---|---|\n")
            for mid, sender, sent, text, read in filas:
                f.write(f"| {mid} | {sender} | {sent} | {text} | "
                        f"{read} |\n")

    def tickets(self, *nombres, epic="epic-t"):
        d = os.path.join(self.gestion, epic, "tickets")
        os.makedirs(d, exist_ok=True)
        for n in nombres:
            with open(os.path.join(d, n + ".md"), "w",
                       encoding="utf-8") as f:
                f.write(f"# {n}\n")

    def status(self, filas, epic="epic-t"):
        d = os.path.join(self.gestion, epic)
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "STATUS.md"), "w",
                   encoding="utf-8") as f:
            f.write("# STATUS\n\n"
                    "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                    "|---|---|---|---|---|---|---|\n")
            for ticket, estado in filas:
                f.write(f"| {ticket} | dream | -- | {estado} | dev | -- "
                        f"| 2026-11-19 |\n")


class RespuestaTest(Base):
    def test_mediana_y_p90_por_buzon(self):
        self.send("PM-a", "PO", "[encargo] T-1 haz X",
                  "2026-11-19 10:00 -0300")
        self.send("PM-a", "PO", "[encargo] T-1 haz Y",
                  "2026-11-19 10:00 -0300")
        self.ack("PM-a", "2026-11-19 10:02 -0300", "M-1")
        self.ack("PM-a", "2026-11-19 10:04 -0300", "M-2")
        self.send("PO", "PM-a", "[encargo] T-1 listo",
                  "2026-11-19 10:00 -0300")
        self.ack("PO", "2026-11-19 10:01 -0300", "M-1")
        r = dream.respuesta_pmpo(dream.buzones_pmpo(self.root))
        self.assertEqual(r["PM-a"], {"n": 2, "mediana_s": 180,
                                     "p90_s": 240})
        self.assertEqual(r["PO"], {"n": 1, "mediana_s": 60,
                                   "p90_s": 60})

    def test_sin_leer_no_cuenta_y_sin_ackeados_sin_dato(self):
        self.send("PM-a", "PO", "[aviso] T-1 hola",
                  "2026-11-19 10:00 -0300")
        r = dream.respuesta_pmpo(dream.buzones_pmpo(self.root))
        self.assertEqual(r["PM-a"], {"n": 0, "mediana_s": None,
                                     "p90_s": None})

    def test_archivo_tambien_mide(self):
        self.archivar_buzon("PM-a", [
            ("M-1", "PO", "2026-10-01 10:00 -0300", "[aviso] T-1 viejo",
             "2026-10-01 10:05 -0300")])
        r = dream.respuesta_pmpo(dream.buzones_pmpo(self.root))
        self.assertEqual(r["PM-a"], {"n": 1, "mediana_s": 300,
                                     "p90_s": 300})


class BloqueoTest(Base):
    def test_primera_respuesta_resuelve(self):
        self.send("PM-a", "PM-b", "[bloqueo] T-1 parado sin X",
                  "2026-11-19 10:00 -0300")
        self.send("PM-a", "PM-a", "[aviso] T-1 va X",
                  "2026-11-19 10:05 -0300")
        self.send("PM-a", "PO", "[aviso] T-1 otro",
                  "2026-11-19 10:09 -0300")
        filas = dream.bloqueos_pmpo(dream.buzones_pmpo(self.root))
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["buzon"], "PM-a")
        self.assertEqual(filas[0]["id"], "M-1")
        self.assertEqual(filas[0]["segundos"], 300)
        self.assertEqual(filas[0]["resuelto_por"], "M-2")

    def test_sistema_no_resuelve(self):
        self.send("PM-a", "PM-b", "[bloqueo] T-1 parado sin X",
                  "2026-11-19 10:00 -0300")
        self.send("PM-a", "wake", "[bloqueo] PM-a M-1 sin leer",
                  "2026-11-19 10:06 -0300")
        filas = dream.bloqueos_pmpo(dream.buzones_pmpo(self.root))
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["id"], "M-1")
        self.assertIsNone(filas[0]["segundos"])
        self.assertIsNone(filas[0]["resuelto_por"])

    def test_encargo_que_cita_bloqueo_no_cuenta(self):
        self.send("PM-a", "PM-cal",
                  "[encargo] revisa M-282 que cita '[bloqueo]' anterior",
                  "2026-11-19 10:00 -0300")
        filas = dream.bloqueos_pmpo(dream.buzones_pmpo(self.root))
        self.assertEqual(filas, [])

    def test_mismo_minuto_id_mayor_resuelve(self):
        self.send("PM-a", "PM-b", "[bloqueo] T-1 parado sin X",
                  "2026-11-19 10:00 -0300")
        self.send("PM-a", "PM-a", "[aviso] T-1 va X",
                  "2026-11-19 10:00 -0300")
        filas = dream.bloqueos_pmpo(dream.buzones_pmpo(self.root))
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["segundos"], 0)
        self.assertEqual(filas[0]["resuelto_por"], "M-2")

    def test_respuesta_con_id_menor_no_resuelve(self):
        self.archivar_buzon("PM-a", [
            ("M-8", "PO", "2026-11-19 10:05 -0300", "[aviso] T-1 va X",
             "2026-11-19 10:06 -0300"),
            ("M-9", "PM-b", "2026-11-19 10:00 -0300",
             "[bloqueo] T-1 parado sin X", "2026-11-19 10:06 -0300")])
        filas = dream.bloqueos_pmpo(dream.buzones_pmpo(self.root))
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["id"], "M-9")
        self.assertIsNone(filas[0]["segundos"])
        self.assertIsNone(filas[0]["resuelto_por"])

    def test_sin_respuesta_sin_resolver(self):
        self.send("PM-a", "PM-b", "[bloqueo] T-1 parado sin X",
                  "2026-11-19 10:00 -0300")
        filas = dream.bloqueos_pmpo(dream.buzones_pmpo(self.root))
        self.assertEqual(len(filas), 1)
        self.assertIsNone(filas[0]["segundos"])


class ReworkTest(Base):
    def _gates(self):
        self.gates([
            {"inicio": "2026-11-19T10:00:00-03:00", "proyecto": "app",
             "ticket": "DREAM-X", "pr": 7, "duracion_s": 60,
             "resultado": "rojo", "carga_1m": 1.0},
            {"inicio": "2026-11-19T11:00:00-03:00", "proyecto": "app",
             "ticket": "DREAM-X", "pr": 7, "duracion_s": 70,
             "resultado": "tope", "carga_1m": 1.0},
            {"inicio": "2026-11-19T12:00:00-03:00", "proyecto": "app",
             "ticket": "DREAM-X", "pr": 8, "duracion_s": 50,
             "resultado": "ok", "carga_1m": 1.0},
        ])

    def test_devolucion_claude_mas_gates_rojos(self):
        self.tickets("DREAM-X")
        self.send("PM-a", "claude", "[bloqueo] DREAM-X devuelto: falta candado",
                  "2026-11-19 10:00 -0300")
        self.send("PM-a", "PO", "[aviso] DREAM-X en curso",
                  "2026-11-19 10:01 -0300")
        self._gates()
        filas = dream.rework_pmpo(dream.buzones_pmpo(self.root),
                                  dream.gates_pmpo(self.gestion),
                                  dream.tickets_pmpo(self.gestion))
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["ticket"], "DREAM-X")
        self.assertEqual(filas[0]["devoluciones"], 1)
        self.assertEqual(filas[0]["gates_rojos"], 2)
        self.assertEqual(filas[0]["prs"], [7])

    def test_aviso_de_claude_no_es_devolucion(self):
        self.tickets("DREAM-X")
        self.send("PM-a", "claude", "[aviso] DREAM-X devuelto: falta candado",
                  "2026-11-19 10:00 -0300")
        self.send("PM-a", "PO", "[aviso] DREAM-X en curso",
                  "2026-11-19 10:01 -0300")
        grupos = dream.buzones_pmpo(self.root)
        tickets = dream.tickets_pmpo(self.gestion)
        self.assertEqual(
            dream.rework_pmpo(grupos, dream.gates_pmpo(self.gestion),
                              tickets), [])
        self.send("PM-a", "claude", "[bloqueo] DREAM-X devuelto: falta candado",
                  "2026-11-19 10:02 -0300")
        grupos = dream.buzones_pmpo(self.root)
        filas = dream.rework_pmpo(grupos, dream.gates_pmpo(self.gestion),
                                  tickets)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["ticket"], "DREAM-X")
        self.assertEqual(filas[0]["devoluciones"], 1)
        self.assertEqual(filas[0]["gates_rojos"], 0)
        self.assertEqual(filas[0]["prs"], [])

    def test_mayusculas_sueltas_y_fechas_no_son_tickets(self):
        self.tickets("DREAM-X")
        self.send("PM-a", "claude",
                  "[bloqueo] AL-DIA sin avance AAAA-MM-DD, D-12 y D-3 parados",
                  "2026-11-19 10:00 -0300")
        self.gates([{"inicio": "2026-11-19T12:00:00-03:00",
                      "proyecto": "app", "ticket": "AL-DIA", "pr": 9,
                      "duracion_s": 50, "resultado": "rojo",
                      "carga_1m": 1.0}])
        grupos = dream.buzones_pmpo(self.root)
        tickets = dream.tickets_pmpo(self.gestion)
        self.assertEqual(
            dream.rework_pmpo(grupos, dream.gates_pmpo(self.gestion),
                              tickets), [])
        self.assertEqual(
            dream.costo_pmpo(grupos, dream.wakes_pmpo(self.root), tickets,
                             dream.cerrados_pmpo(grupos, self.gestion,
                                                 tickets)), [])

    def test_devuelto_de_claude_cuenta_como_devolucion(self):
        self.tickets("DREAM-X")
        with open(inbox_mod.path_of(self.root, "PM-a"), "w", encoding="utf-8") as f:
            f.write(inbox_mod.HEADER.format(pm="PM-a") + inbox_mod.Message(
                "M-1", "claude", "2026-11-19 10:00 -0300",
                "[devuelto] DREAM-X: falta candado", "unread").row() + "\n")
        filas = dream.rework_pmpo(dream.buzones_pmpo(self.root),
                                  dream.gates_pmpo(self.gestion),
                                  dream.tickets_pmpo(self.gestion))
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["ticket"], "DREAM-X")
        self.assertEqual(filas[0]["devoluciones"], 1)

    def test_encargo_que_cita_bloqueo_no_es_devolucion(self):
        self.tickets("DREAM-X")
        self.send("PM-a", "claude",
                  "[encargo] DREAM-X cita '[bloqueo]' previo para contexto",
                  "2026-11-19 10:00 -0300")
        grupos = dream.buzones_pmpo(self.root)
        self.assertEqual(
            dream.rework_pmpo(grupos, dream.gates_pmpo(self.gestion),
                              dream.tickets_pmpo(self.gestion)), [])

    def test_ticket_minuscula_y_sin_guion_cuenta(self):
        self.tickets("DREAM-F2b", "WAKES")
        self.send("PM-a", "claude",
                  "[bloqueo] DREAM-F2b devuelto: falta candado",
                  "2026-11-19 10:00 -0300")
        self.send("PM-a", "mergear",
                  "[encargo] WAKES integrado: PR #7 mergeado en main abc123.",
                  "2026-11-19 10:01 -0300")
        grupos = dream.buzones_pmpo(self.root)
        tickets = dream.tickets_pmpo(self.gestion)
        filas = dream.rework_pmpo(grupos, dream.gates_pmpo(self.gestion),
                                  tickets)
        self.assertEqual([f["ticket"] for f in filas], ["DREAM-F2b"])
        self.assertEqual(filas[0]["devoluciones"], 1)
        costo = dream.costo_pmpo(grupos, dream.wakes_pmpo(self.root),
                                 tickets,
                                 dream.cerrados_pmpo(grupos, self.gestion,
                                                     tickets))
        self.assertEqual([c["ticket"] for c in costo], ["WAKES"])
        self.assertEqual(costo[0]["mensajes"], 1)

    def test_prefijo_de_otro_ticket_no_cuenta(self):
        self.tickets("DREAM-X")
        self.send("PM-a", "claude", "[bloqueo] DREAM-XY devuelto: otro",
                  "2026-11-19 10:00 -0300")
        grupos = dream.buzones_pmpo(self.root)
        self.assertEqual(
            dream.rework_pmpo(grupos, dream.gates_pmpo(self.gestion),
                              dream.tickets_pmpo(self.gestion)), [])

    def test_gate_ok_no_cuenta(self):
        self.tickets("DREAM-X")
        self.gates([{"inicio": "2026-11-19T12:00:00-03:00",
                     "proyecto": "app", "ticket": "DREAM-X", "pr": 8,
                     "duracion_s": 50, "resultado": "ok",
                     "carga_1m": 1.0}])
        filas = dream.rework_pmpo(dream.buzones_pmpo(self.root),
                                  dream.gates_pmpo(self.gestion),
                                  dream.tickets_pmpo(self.gestion))
        self.assertEqual(filas, [])


class CostoTest(Base):
    def test_cerrado_cuenta_mensajes_y_wakes(self):
        self.tickets("DREAM-X")
        self.send("PM-a", "PO", "[encargo] DREAM-X haz algo",
                  "2026-11-19 10:00 -0300")
        self.send("PO", "mergear",
                  "[encargo] DREAM-X integrado: PR #7 mergeado en main abc123; "
                  "Marca closed en STATUS.md.",
                  "2026-11-19 10:10 -0300")
        self.send("PM-a", "PO", "[aviso] DREAM-Y en curso",
                  "2026-11-19 10:11 -0300")
        self.wakes(["2026-11-19 10:01 -0300 PM-a woke sid-1 for M-1",
                    "2026-11-19 10:02 -0300 PO woke sid-2 for M-1"])
        grupos = dream.buzones_pmpo(self.root)
        tickets = dream.tickets_pmpo(self.gestion)
        filas = dream.costo_pmpo(grupos, dream.wakes_pmpo(self.root),
                                 tickets,
                                 dream.cerrados_pmpo(grupos, self.gestion,
                                                     tickets))
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["ticket"], "DREAM-X")
        self.assertEqual(filas[0]["mensajes"], 2)
        self.assertEqual(filas[0]["wakes"], 2)

    def test_wake_de_otro_buzon_no_contamina(self):
        self.tickets("DREAM-X")
        self.send("PM-a", "PO", "[aviso] DREAM-X en curso",
                  "2026-11-19 10:00 -0300")
        self.send("PM-a", "mergear",
                  "[encargo] DREAM-X integrado: PR #7 mergeado en main abc123.",
                  "2026-11-19 10:01 -0300")
        self.wakes(["2026-11-19 10:02 -0300 PO woke sid-9 for M-1"])
        grupos = dream.buzones_pmpo(self.root)
        tickets = dream.tickets_pmpo(self.gestion)
        filas = dream.costo_pmpo(grupos, dream.wakes_pmpo(self.root),
                                 tickets,
                                 dream.cerrados_pmpo(grupos, self.gestion,
                                                     tickets))
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["mensajes"], 2)
        self.assertEqual(filas[0]["wakes"], 0)

    def test_sin_cierre_no_sale(self):
        self.tickets("DREAM-Y")
        self.send("PM-a", "PO", "[aviso] DREAM-Y en curso",
                  "2026-11-19 10:00 -0300")
        grupos = dream.buzones_pmpo(self.root)
        tickets = dream.tickets_pmpo(self.gestion)
        filas = dream.costo_pmpo(grupos, dream.wakes_pmpo(self.root),
                                 tickets,
                                 dream.cerrados_pmpo(grupos, self.gestion,
                                                     tickets))
        self.assertEqual(filas, [])

    def test_pregunta_para_mergear_no_cierra(self):
        self.tickets("DREAM-X")
        self.send("PM-a", "PO", "[aviso] DREAM-X OK para mergear?",
                  "2026-11-19 10:00 -0300")
        grupos = dream.buzones_pmpo(self.root)
        tickets = dream.tickets_pmpo(self.gestion)
        filas = dream.costo_pmpo(grupos, dream.wakes_pmpo(self.root),
                                 tickets,
                                 dream.cerrados_pmpo(grupos, self.gestion,
                                                     tickets))
        self.assertEqual(filas, [])

    def test_fila_closed_cierra_sin_aviso(self):
        self.tickets("DREAM-X")
        self.send("PM-a", "PO", "[aviso] DREAM-X en curso",
                  "2026-11-19 10:00 -0300")
        self.status([("DREAM-X", "closed 2026-11-19 (PR 7 mergeado)")])
        grupos = dream.buzones_pmpo(self.root)
        tickets = dream.tickets_pmpo(self.gestion)
        filas = dream.costo_pmpo(grupos, dream.wakes_pmpo(self.root),
                                 tickets,
                                 dream.cerrados_pmpo(grupos, self.gestion,
                                                     tickets))
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["ticket"], "DREAM-X")
        self.assertEqual(filas[0]["mensajes"], 1)
        self.assertEqual(filas[0]["wakes"], 0)


class CliTest(Base):
    def _cli(self, *args):
        return subprocess.run(
            [sys.executable, str(ruta_vieja("dream")),
             *args], capture_output=True, text=True, cwd=RAIZ, timeout=60)

    def test_cli_pmpo_ok(self):
        self.send("PM-a", "PO", "[aviso] DREAM-X cerrado",
                  "2026-11-19 10:00 -0300")
        r = self._cli("pmpo", self.gestion)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("respuesta", r.stdout)
        self.assertIn("bloqueos", r.stdout)
        self.assertIn("rework", r.stdout)
        self.assertIn("costo", r.stdout)

    def test_cli_pmpo_sin_buzon_sale_1(self):
        r = self._cli("pmpo", os.path.join(self.tmp.name, "vacia"))
        self.assertEqual(r.returncode, 1)
        self.assertIn("buzón", r.stderr)

    def test_cli_pmpo_sin_argumentos_falla_uso(self):
        r = self._cli("pmpo")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("Uso:", r.stderr)


if __name__ == "__main__":
    unittest.main()
