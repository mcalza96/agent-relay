"""Candados de `lanzables(gestion)` (SOLAPE-POR-LINEA).

La elegibilidad tiene una sola lista. El solape nace de UN conjunto: los Files de
los tickets con línea abierta y trabajo sin integrar (registro `.lineas` + log de
lanzamientos), no del texto escrito a mano en la fila ni de un recibo con PR.
Trasladan aquí, 1:1 y con la semántica nueva, los casos de solape que antes vivían
en `test_cupo_ocioso.py`; el resto de razones de bloqueo se conserva igual.
"""
import datetime
import json
import os
import subprocess
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from unittest.mock import patch

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 23, 12, 0, tzinfo=TZ)
CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n" \
           "|---|---|---|---|---|---|---|\n"


class LanzablesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        self.status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        self.status_filas([])
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)

    def tearDown(self):
        self.tmp.cleanup()

    def hace(self, minutos):
        return (HOY - datetime.timedelta(minutes=minutos)).strftime(inbox.FMT)

    def status_filas(self, filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    def fila(self, ticket, dep="-", state="pending", updated=None):
        return (f"| {ticket} algo | pm/a | {dep} | {state} | - | - | "
                f"{updated or self.hace(60)} |\n")

    def ticket(self, ticket, archivos):
        cuerpo = f"# {ticket}\n\n## Files\n\n" + "".join(f"- `{a}`\n" for a in archivos)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def linea(self, nombre, pm="PM-a"):
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        datos = {"linea": nombre, "pm": pm, "branch": "pm/" + nombre}
        with open(os.path.join(self.root, ".lineas", nombre + ".json"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def lanzamiento(self, pid, ticket="QQ-B", linea=None):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        sesion = "ses-" + pid
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": pid, "pm": "PM-a", "ticket": ticket,
                                "session": sesion, "status": "pending",
                                "linea": linea}) + "\n")
        with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), "a", encoding="utf-8") as f:
            f.write(sesion + "\n")  # ya procesado por el reap: no ocupa cupo

    def delivery(self, pid, pr=None, integrada=False):
        datos = {"id": pid, "status": "delivered", "linea": "l-b"}
        if pr is not None:
            datos["pr"] = pr
        if integrada:
            datos["linea_integrada"] = "a" * 40
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def motivos(self):
        return {r["ticket"]: r["motivo"] for r in inbox.lanzables(self.gestion)}

    # --- candados SOLAPE-POR-LINEA (rojo antes del fix, verde después) ---

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_fila_in_progress_sin_linea_ni_pedido_no_frena(self):
        self.status_filas([self.fila("QQ-A"), self.fila("QQ-B", state="in progress")])
        for t in ("QQ-A", "QQ-B"):
            self.ticket(t, ["scripts/a.py"])
        self.assertIsNone(self.motivos()["QQ-A"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_linea_abierta_con_trabajo_sin_integrar_frena_aunque_fila_pending(self):
        self.status_filas([self.fila("QQ-A"), self.fila("QQ-B")])
        for t in ("QQ-A", "QQ-B"):
            self.ticket(t, ["scripts/a.py"])
        self.linea("l-b")
        self.lanzamiento("ped-b", ticket="QQ-B", linea="l-b")
        self.delivery("ped-b")  # entrega sin integrar, sin PR
        self.assertEqual(self.motivos()["QQ-A"], "espera a QQ-B en la línea l-b")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_pr_sin_linea_abierta_ya_no_frena(self):
        self.status_filas([self.fila("QQ-9", state="closed"), self.fila("QQ-1")])
        self.ticket("QQ-9", ["scripts/x.py"])
        self.ticket("QQ-1", ["scripts/x.py"])
        self.lanzamiento("ped-1", ticket="QQ-9")
        self.delivery("ped-1", pr=77)
        self.assertIsNone(self.motivos()["QQ-1"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_linea_cerrada_no_frena(self):
        self.status_filas([self.fila("QQ-A"), self.fila("QQ-B")])
        for t in ("QQ-A", "QQ-B"):
            self.ticket(t, ["scripts/a.py"])
        self.linea("l-b")
        self.lanzamiento("ped-b", ticket="QQ-B", linea="l-b")
        self.delivery("ped-b", pr=77, integrada=True)
        # El head ya está en main lo dice git, no un campo del registro (RUST-52:
        # el binario lo pregunta a un repo real; el parche de Python ya no llega).
        repo = os.path.join(self.tmp.name, "repo")
        for args in (["init", "-q", "-b", "main", repo],
                     ["-C", repo, "-c", "user.email=t@t", "-c", "user.name=t",
                      "commit", "-q", "--allow-empty", "-m", "base"],
                     ["-C", repo, "branch", "pm/l-b"],
                     ["-C", repo, "update-ref", "refs/remotes/origin/main", "main"]):
            subprocess.run(["git", *args], check=True, capture_output=True)
        with open(os.path.join(self.root, ".lineas", "l-b.json"), "w", encoding="utf-8") as f:
            json.dump({"linea": "l-b", "pm": "PM-a", "branch": "pm/l-b", "project": repo}, f)
        self.assertIsNone(self.motivos()["QQ-A"])

    # --- resto de razones: igual que antes, 1:1 ---

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_dependencia_abierta_bloquea_y_cierra_desbloquea(self):
        self.status_filas([self.fila("QQ-A"), self.fila("QQ-B", dep="depende: QQ-A")])
        self.ticket("QQ-A", ["scripts/a.py"])
        self.ticket("QQ-B", ["scripts/b.py"])
        por_ticket = {r["ticket"]: r for r in inbox.lanzables(self.gestion)}
        self.assertEqual(set(por_ticket), {"QQ-A", "QQ-B"})
        self.assertEqual(por_ticket["QQ-A"]["pm"], "PM-a")
        self.assertEqual(por_ticket["QQ-A"]["files"], ["scripts/a.py"])
        self.assertIsNone(por_ticket["QQ-A"]["motivo"])
        self.assertEqual(por_ticket["QQ-B"]["motivo"], "dependencia abierta: QQ-A")
        self.status_filas([self.fila("QQ-A", state="closed"),
                           self.fila("QQ-B", dep="depende: QQ-A")])
        self.assertIsNone({r["ticket"]: r for r in inbox.lanzables(self.gestion)}["QQ-B"]["motivo"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_marcas_y_congelamiento_bloquean_con_su_motivo(self):
        self.status_filas([
            self.fila("QQ-1", state="pending (NO lanzar hasta OK dueño)"),
            self.fila("QQ-2"),
        ])
        self.ticket("QQ-1", ["scripts/1.py"])
        self.ticket("QQ-2", ["scripts/2.py"])
        os.makedirs(os.path.join(self.gestion, "decisiones"), exist_ok=True)
        with open(os.path.join(self.gestion, "decisiones", "D.md"), "w", encoding="utf-8") as f:
            f.write("estado: vigente\n\ncongela: scripts/2.py\n")
        motivos = self.motivos()
        self.assertEqual(motivos["QQ-1"], "marca «NO lanzar»")
        self.assertIn("congela", motivos["QQ-2"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_archivos_declarados_bloquea(self):
        self.status_filas([self.fila("QQ-1")])
        self.ticket("QQ-1", [])
        self.assertEqual(self.motivos()["QQ-1"], "sin archivos declarados")


if __name__ == "__main__":
    unittest.main()
