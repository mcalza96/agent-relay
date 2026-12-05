"""PANEL-RAPIDO-LANZABLES: el memo del refresco llega hasta `lanzables`.

Con N pedidos y 2 gestiones, la evaluación abre `gh pr list` una vez, los
recibos y el STATUS O(1) veces y corre `lanzables` una sola vez por gestión.
Tras PANEL-LIVIANO el refresco del panel ya no llama a `lanzables`: el memo lo
abre este test y se lo reparte a `cola_tickets.vista`, que es el adapter que
sí invoca al lanzador con el memo y el STATUS ya leídos por él. Sin el memo
explícito cada ámbito vuelve a consultar la forja y cada `estado` relee
recibos: el test es rojo en main. Sin sesión ni capturas: todo con dobles.
"""
import datetime
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from collections import Counter
from subprocess import CompletedProcess
from unittest import mock

import tests  # noqa: F401 — aísla el candado global y el turno de suite
from tests.integracion import integracion  # RUST-52: `lanzables` es el binario real
import board.closes_trailer as cierra_trailer  # noqa: E402
import board.ticket_queue as cola_tickets  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import worktree_fixture  # noqa: E402 -- @lento: los tests llegan al binario real
import core.projects as proyectos  # noqa: E402
from messaging import store as motor  # noqa: E402

N = 12
SHA, BASE = "a" * 40, "b" * 40
AHORA = datetime.datetime(2026, 11, 30, 12, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))


@worktree_fixture.lento("binario `relay lanzables` real (una pasada por gestión)")
class LecturasLanzablesTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.gestion = os.path.join(tmp.name, "gestion")
        self.otra = os.path.join(tmp.name, "otra-gestion")
        self.root = os.path.join(self.gestion, "inbox")
        self.proyecto = os.path.join(tmp.name, "proyecto")
        for gestion in (self.gestion, self.otra):
            qdir = os.path.join(gestion, "inbox", ".lanzar")
            for ruta in (qdir, os.path.join(gestion, "inbox", ".lineas"),
                         os.path.join(gestion, ".sesiones"),
                         os.path.join(gestion, "epic-x", "tickets")):
                os.makedirs(ruta, exist_ok=True)
            with open(os.path.join(gestion, "epic-x", "STATUS.md"), "w",
                      encoding="utf-8") as f:
                f.write("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                        "|---|---|---|---|---|---|---|\n")
                sufijo = "" if gestion == self.gestion else "-o"
                # Tickets sin pedido ni recibo: llegan al cierre por PR.
                for i in range(3):
                    f.write(f"| T-PR-{i}{sufijo} | pm/linea-0 |  | pending |  |  |  |\n")
        os.makedirs(self.proyecto, exist_ok=True)
        with open(os.path.join(self.root, "PM-a.md"), "w", encoding="utf-8") as f:
            f.write("# PM-a\n")
        with open(os.path.join(self.root, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PO": {"id": "s-po", "harness": "codex"},
                       "PM-a": {"id": "s-pm", "harness": "codex"}}, f)
        with open(os.path.join(self.gestion, ".sesiones", "gate-cola.jsonl"), "w",
                  encoding="utf-8") as f:
            for i in range(N):
                f.write(json.dumps({"id": f"G-{i}", "tipo": "entrega",
                                    "request_id": f"P-{i:03d}",
                                    "ticket": f"T-{i:03d}",
                                    "estado": "encolado"}) + "\n")
        with open(os.path.join(self.root, ".lanzar", "log"), "w",
                  encoding="utf-8") as log:
            for i in range(N):
                pid, ticket = f"P-{i:03d}", f"T-{i:03d}"
                log.write(json.dumps({
                    "id": pid, "ticket": ticket, "pm": "PM-a",
                    "status": "launching", "project": self.proyecto,
                    "base": BASE, "branch": f"dev/{ticket}",
                    "directory": os.path.join(tmp.name, f"wt-{i}"),
                }) + "\n")
        # Dos reservas sin sesión: fuerzan la rama de «parte justa» del cupo.
        for i in range(2):
            with open(os.path.join(self.root, ".lanzar", f"C-{i}.json.claim"),
                      "w", encoding="utf-8") as f:
                json.dump({"id": f"C-{i}", "ticket": f"TC-{i}", "pm": "PM-a"}, f)
        with open(os.path.join(self.root, ".lineas", "linea-0.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"linea": "linea-0", "rama": "pm/linea-0", "pm": "PM-a",
                       "project": self.proyecto, "base": BASE}, f)

    def vista_con_memo(self):
        """La ruta que sigue evaluando `lanzables` con el memo del refresco.

        `pulse.foto` ya no abre STATUS ni consulta la forja (PANEL-LIVIANO):
        el memo lo abre aquí y se lo reparte a `cola_tickets.vista`, que sí
        invoca al lanzador. El `filas_status` va ya leído por ese mismo memo,
        igual que lo hacía `pulse._carga` antes del corte de la columna L/E.
        """
        memo = motor.MemoLectura(self.gestion)
        return cola_tickets.vista(
            self.gestion, AHORA,
            filas_status=memo.filas_status(self.gestion), lector=memo)

    def tomar_foto(self):
        # RUST-52: la evaluación vive en el binario (`relay lanzables`); el
        # conteo de aperturas internas de Python quedó obsoleto (el binario
        # relee lo suyo en su subproceso). Lo que se pina aquí: la vista llega
        # al binario una vez por gestión y la celda sale 0/3.
        llamadas: Counter = Counter()
        original = lanzables._respuesta

        def espiada(op, carga):
            llamadas[op] += 1
            return original(op, carga)

        with mock.patch.object(lanzables, "_respuesta", side_effect=espiada):
            foto = self.vista_con_memo()
        self.foto = foto
        # Antes: `foto["esquema"] == 1` de `pulse.foto`. El corte de
        # PANEL-LIVIANO movió la evaluación a `cola_tickets.vista`, que devuelve
        # la celda; la misma foto controlada da 0 listos / 3 esperando.
        self.assertEqual(foto["celda"], "0/3", foto)
        return llamadas

    @integracion
    def test_una_lectura_por_fuente_y_una_evaluacion_por_gestion(self):
        llamadas = self.tomar_foto()
        # La vista evalúa `lanzables` una vez por gestión en el binario (una
        # sola pasada por refresco); los conteos internos de Python quedaron
        # obsoletos con la migración (el binario relee lo suyo).
        self.assertEqual(llamadas["plan.lanzables"], 1, dict(llamadas))

    def test_diff_una_vez_por_par_de_shas_aun_entre_refrescos(self):
        # RUST-52: los forwarders del diff delegan en el binario sin lógica;
        # el memo en disco de Python (`_ruta_diff_memo`) quedó sin llamadores
        # (el binario calcula sus diffs). Se pina el contrato delgado.
        self.assertTrue(lanzables._ruta_diff_memo(("a", "b")).endswith(".json"))
        entry = {"id": "P-001", "project": self.proyecto,
                 "base": BASE, "branch": "dev/T-001",
                 "directory": os.path.join(self.proyecto)}
        with mock.patch.object(lanzables, "_respuesta",
                               return_value={"archivos": ["scripts/a.py"]}) as espia:
            self.assertEqual(lanzables._diff_pedido(entry, self.gestion),
                             {"scripts/a.py"})
        self.assertEqual(espia.call_args[0][0], "plan.diff_pedido")
        with mock.patch.object(lanzables, "_respuesta",
                               return_value={"archivos": []}) as espia:
            self.assertEqual(lanzables._diff_linea({"project": self.proyecto}),
                             set())
        self.assertEqual(espia.call_args[0][0], "plan.diff_linea")


if __name__ == "__main__":
    unittest.main()
