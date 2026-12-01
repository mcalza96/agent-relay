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
import board.closes_trailer as cierra_trailer  # noqa: E402
import board.ticket_queue as cola_tickets  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import core.projects as proyectos  # noqa: E402
from worktree import state_store as motor  # noqa: E402

N = 12
SHA, BASE = "a" * 40, "b" * 40
AHORA = datetime.datetime(2026, 11, 30, 12, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))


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
        conteos = Counter()
        eval_sin, eval_con, diffs = Counter(), Counter(), Counter()
        real_run = subprocess.run

        def git_falso(args, **kw):
            if not args or args[0] != "git":
                return real_run(args, **kw)
            cmd = args[3] if len(args) > 3 else ""
            conteos["git:" + str(cmd)] += 1
            if cmd == "rev-parse":
                return CompletedProcess(args, 0, SHA + "\n", "")
            if cmd in ("for-each-ref", "log", "diff", "merge-tree"):
                return CompletedProcess(args, 0, "", "")
            return CompletedProcess(args, 0, "", "")

        def contar(obj, nombre, clave):
            original = getattr(obj, nombre)

            def envuelto(*a, **k):
                conteos[clave] += 1
                return original(*a, **k)

            return mock.patch.object(obj, nombre, envuelto)

        def contar_eval(nombre, destino):
            original = getattr(lanzables, nombre)

            def envuelto(gestion, *a, **k):
                destino[os.path.realpath(gestion)] += 1
                return original(gestion, *a, **k)

            return mock.patch.object(lanzables, nombre, envuelto)

        def contar_diff(entry, gestion):
            diffs[entry.get("id")] += 1
            return set()

        parches = [
            contar(motor, "_recibos_de", "recibos"),
            contar(gate_cola, "_leer", "gate_cola"),
            contar(inbox, "_filas_status", "filas_status"),
            mock.patch.object(pr_watch, "_gh",
                              side_effect=lambda *a, **k: (
                                  conteos.update(gh_pr_list=conteos["gh_pr_list"] + 1)
                                  or "[]")),
            contar_eval("_evaluar_sin_cupo", eval_sin),
            contar_eval("_evaluar_con_indice", eval_con),
            mock.patch.object(lanzables, "_diff_pedido", contar_diff),
            mock.patch.object(proyectos, "gestiones",
                              return_value=[self.gestion, self.otra]),
            mock.patch.object(cierra_trailer, "repo_de",
                              return_value=self.proyecto),
            mock.patch.object(lanzables, "MAX_GLOBAL", 16),
            mock.patch("subprocess.run", side_effect=git_falso),
        ]
        from contextlib import ExitStack
        with ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            foto = self.vista_con_memo()
        self.foto = foto
        # Antes: `foto["esquema"] == 1` de `pulse.foto`. El corte de
        # PANEL-LIVIANO movió la evaluación a `cola_tickets.vista`, que devuelve
        # la celda; la misma foto controlada da 0 listos / 3 esperando.
        self.assertEqual(foto["celda"], "0/3", foto)
        return {
            "recibos": conteos["recibos"],
            "gate_cola": conteos["gate_cola"],
            "filas_status": conteos["filas_status"],
            "gh_pr_list": conteos["gh_pr_list"],
            "eval_sin": eval_sin[os.path.realpath(self.gestion)],
            "eval_con": eval_con[os.path.realpath(self.gestion)],
            "diffs": sum(diffs.values()),
            "diffs_repetidos": sum(1 for n in diffs.values() if n > 1),
        }

    def test_una_lectura_por_fuente_y_una_evaluacion_por_gestion(self):
        c = self.tomar_foto()
        self.assertEqual(c["eval_sin"], 1, c)
        self.assertEqual(c["eval_con"], 1, c)
        self.assertEqual(c["gh_pr_list"], 1, c)
        self.assertLessEqual(c["recibos"], 4, c)
        self.assertLessEqual(c["gate_cola"], 4, c)
        self.assertLessEqual(c["filas_status"], 4, c)
        self.assertEqual(c["diffs_repetidos"], 0, c)

    def test_diff_una_vez_por_par_de_shas_aun_entre_refrescos(self):
        memo_dir = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, memo_dir, ignore_errors=True)
        pares = Counter()
        real_run = subprocess.run

        def git_falso(args, **kw):
            if args and args[0] == "git":
                cmd = args[3] if len(args) > 3 else ""
                if cmd == "rev-parse":
                    rama = args[5] if len(args) > 5 else "?"
                    sha = hashlib.sha256(rama.encode()).hexdigest()
                    return CompletedProcess(args, 0, sha + "\n", "")
                if cmd == "diff":
                    base, _, punta = args[-1].partition("...")
                    if base == BASE and punta:
                        pares[args[-1]] += 1
                return CompletedProcess(args, 0, "", "")
            return real_run(args, **kw)

        def ruta_memo(clave):
            digesto = hashlib.sha256(json.dumps(clave, sort_keys=True).encode()).hexdigest()
            return os.path.join(memo_dir, digesto[:24] + ".json")

        parches = [
            mock.patch.object(lanzables, "_ruta_diff_memo", ruta_memo),
            mock.patch.object(pr_watch, "_gh", return_value="[]"),
            mock.patch.object(proyectos, "gestiones",
                              return_value=[self.gestion, self.otra]),
            mock.patch.object(cierra_trailer, "repo_de",
                              return_value=self.proyecto),
            mock.patch("subprocess.run", side_effect=git_falso),
        ]
        from contextlib import ExitStack
        with ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            self.vista_con_memo()
            self.vista_con_memo()
        self.assertEqual(len(pares), N, dict(pares))
        self.assertTrue(all(n == 1 for n in pares.values()), dict(pares))


if __name__ == "__main__":
    unittest.main()
