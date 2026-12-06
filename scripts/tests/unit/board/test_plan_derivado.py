"""Candado PLAN-DERIVADO (D-26b).

Un plan declara `tickets: A, B, C` en decisiones/ con el mismo mecanismo de
encabezados que `estado:`/`caduca:`. El avance se deriva del tablero: nadie
mantiene a mano una checklist. `check_decisiones` marca las casillas del plan
vigente y `pendientes` muestra «N/M en main; sigue X (motivo)», sin escribir.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest

from integracion import integracion  # noqa: E402  # RUST-52
import worktree_fixture  # noqa: E402  # RUST-52

HERE = os.path.dirname(__file__)
import board.focus as focus  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.pending as pendientes  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 27, 12, 0, tzinfo=TZ)
CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n" \
           "|---|---|---|---|---|---|---|\n"


class PlanDerivadoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "decisiones"))
        self.focus_root = os.path.join(self.gestion, "focus")
        os.makedirs(os.path.join(self.focus_root, "lines"))
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        self.status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        self.filas([])
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)

    def decision(self, rel, estado="vigente", tickets=None, caduca="-", body="texto"):
        lineas = ["# D", "", f"estado: {estado}"]
        if tickets is not None:
            lineas.append("tickets: " + ", ".join(tickets))
        lineas += [f"caduca: {caduca}", "", body]
        with open(os.path.join(self.gestion, "decisiones", rel), "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def filas(self, filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    def fila(self, ticket, state="pending", dep="-"):
        return (f"| {ticket} algo | pm/a | {dep} | {state} | - | - | "
                f"{(HOY - datetime.timedelta(minutes=60)).strftime(inbox.FMT)} |\n")

    def instantanea(self):
        """Lo que una proyección de solo lectura no debe tocar."""
        datos = {}
        for base, _dirs, archivos in os.walk(self.gestion):
            for nombre in archivos:
                if nombre == ".check-estado.json" or nombre.endswith(".md"):
                    p = os.path.join(base, nombre)
                    with open(p, "rb") as f:
                        datos[p] = f.read()
        return datos

    # --- encabezado -------------------------------------------------------

    def test_tickets_header_mismo_mecanismo_que_estado(self):
        texto = "estado: vigente\ntickets: PLAN-A, PLAN-B, PLAN-C\ncaduca: -\n"
        self.assertEqual(focus.tickets_header(texto), ["PLAN-A", "PLAN-B", "PLAN-C"])
        self.assertEqual(focus.decision_header(texto, "estado"), "vigente")
        self.assertEqual(focus.decision_header(texto, "caduca"), "-")
        self.assertEqual(focus.tickets_header("estado: vigente\ncaduca: -\n"), [])
        self.assertEqual(focus.tickets_header("tickets: -\n"), [])

    # --- check_decisiones -------------------------------------------------

    @integracion  # RUST-70: `check_decisiones` lee `_filas_status`, que deriva en `relay status` (D-329)
    @worktree_fixture.lento("binario `relay status` real (RUST-70)")
    def test_decision_vigente_sale_marcada_con_casillas(self):
        self.decision("plan.md", tickets=["PLAN-A", "PLAN-B", "PLAN-C"])
        self.filas([self.fila("PLAN-A", "closed (auto: abc123 en origin/main)"),
                    self.fila("PLAN-B"), self.fila("PLAN-C")])
        flags, avisos = focus.check_decisiones(
            os.path.join(self.gestion, "decisiones"), self.focus_root)
        self.assertEqual(flags, [], flags)
        self.assertTrue(any("plan.md: plan 1/3 en main" in a for a in avisos), avisos)
        self.assertTrue(any("[x] PLAN-A" in a for a in avisos), avisos)
        self.assertTrue(any("[ ] PLAN-B" in a for a in avisos), avisos)
        self.assertTrue(any("[ ] PLAN-C" in a for a in avisos), avisos)
        self.assertFalse(any("archívalo" in a for a in avisos), avisos)

    @integracion  # RUST-70: `check_decisiones` lee `_filas_status`, que deriva en `relay status` (D-329)
    @worktree_fixture.lento("binario `relay status` real (RUST-70)")
    def test_plan_todo_cerrado_dice_archivalo(self):
        self.decision("plan.md", tickets=["PLAN-A", "PLAN-B"])
        self.filas([self.fila("PLAN-A", "closed (auto: abc123)"),
                    self.fila("PLAN-B", "closed (auto: def456)")])
        flags, avisos = focus.check_decisiones(
            os.path.join(self.gestion, "decisiones"), self.focus_root)
        self.assertEqual(flags, [], flags)
        self.assertTrue(any("archívalo: 2/2 en main" in a for a in avisos), avisos)
        self.assertTrue(any("[x] PLAN-A" in a for a in avisos), avisos)
        self.assertTrue(any("[x] PLAN-B" in a for a in avisos), avisos)
        self.assertFalse(any("[ ]" in a for a in avisos), avisos)

    def test_plan_no_vigente_no_se_marca(self):
        self.decision("plan.md", estado="mixta", tickets=["PLAN-A", "PLAN-B"])
        flags, avisos = focus.check_decisiones(
            os.path.join(self.gestion, "decisiones"), self.focus_root)
        self.assertEqual((flags, avisos), ([], []))
        self.assertFalse(any("[" in a for a in avisos), avisos)

    def test_decision_sin_tickets_no_cambia_el_lint(self):
        self.decision("nota.md")
        self.assertEqual(focus.check_decisiones(
            os.path.join(self.gestion, "decisiones"), self.focus_root), ([], []))

    # --- pendientes -------------------------------------------------------

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_pendientes_muestra_avance_y_sigue_con_motivo(self):
        self.decision("plan.md", tickets=["PLAN-A", "PLAN-B", "PLAN-C"])
        # PLAN-A en main; PLAN-B sin archivos declarados; PLAN-C sin fila.
        self.filas([self.fila("PLAN-A", "closed (auto: abc123 en origin/main)"),
                    self.fila("PLAN-B")])
        antes = self.instantanea()
        salida = pendientes.pendientes(self.root, "PO", today=HOY)
        self.assertEqual(self.instantanea(), antes, "la proyección escribió algo")
        self.assertIn("plan plan.md: 1/3 en main; sigue PLAN-B (sin archivos declarados)", salida)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_pendientes_plan_completo_dice_archivalo(self):
        self.decision("plan.md", tickets=["PLAN-A", "PLAN-B"])
        self.filas([self.fila("PLAN-A", "closed (auto: abc123)"),
                    self.fila("PLAN-B", "closed 2026-11-26 (PR 1 mergeado)")])
        salida = pendientes.pendientes(self.root, "PO", today=HOY)
        self.assertIn("plan plan.md: 2/2 en main; archívalo", salida)
        self.assertNotIn("sigue PLAN", salida)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_avance_es_el_mismo_en_lint_y_proyeccion(self):
        # Un solo cálculo: ni el lint ni la proyección cuentan distinto.
        tickets = ["PLAN-A", "PLAN-B", "PLAN-C"]
        self.decision("plan.md", tickets=tickets)
        self.filas([self.fila("PLAN-A", "closed (auto: abc123)"), self.fila("PLAN-B")])
        estados = focus.estados_tablero(self.focus_root)
        av = focus.avance_plan(tickets, estados)
        self.assertEqual((av["main"], av["total"], av["sigue"]), (1, 3, "PLAN-B"))
        salida = pendientes.pendientes(self.root, "PO", today=HOY)
        self.assertIn("plan plan.md: 1/3 en main", salida)


if __name__ == "__main__":
    unittest.main()
