"""SOLAPE-A-LA-LINEA: un ticket que choca con una sola línea abierta se encola en ella.

Rojo sin el fix: `lanzables` devuelve «solapa con T1 en línea abierta» y no
trae `linea`. Verde: el archivo decide la línea, el PM dueño de la línea
lanza, y el caso «espera» queda como caso particular de la misma regla.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
import messaging.mailbox as inbox  # noqa: E402
import board.launchable as lanzables  # noqa: E402
from tests.integracion import integracion  # RUST-52: `lanzables` es el binario real
import worktree_fixture  # noqa: E402


TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 26, 12, 0, tzinfo=TZ)
CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n" \
           "|---|---|---|---|---|---|---|\n"


@integracion
@worktree_fixture.lento("binario `relay lanzables` real + diffs de git por línea")
class SolapeALaLineaTest(unittest.TestCase):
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
            json.dump({"PM-a": {"id": "ses-a", "harness": "opencode"},
                       "PM-b": {"id": "ses-b", "harness": "opencode"}}, f)

    def hace(self, minutos):
        return (HOY - datetime.timedelta(minutes=minutos)).strftime(inbox.FMT)

    def filas(self, filas):
        with open(self.status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA + "".join(filas))

    def fila(self, ticket, lane="pm/a", dep="-", estado="pending"):
        return (f"| {ticket} algo | {lane} | {dep} | {estado} | - | - | "
                f"{self.hace(60)} |\n")

    def ticket(self, ticket, archivos, linea=None):
        cabecera = f"# {ticket}\n\n" + (f"**Línea:** {linea}\n\n" if linea else "")
        cuerpo = cabecera + "## Files\n\n" + "".join(f"- `{a}`\n" for a in archivos)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def linea(self, nombre, pm="PM-a", status="open"):
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", nombre + ".json"),
                  "w", encoding="utf-8") as f:
            json.dump({"linea": nombre, "pm": pm, "branch": "pm/" + nombre,
                       "status": status}, f)

    def pedido(self, pid, ticket, linea, integrada=False):
        """Pedido con recibo: vivo en la línea, integrado solo si se pide."""
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        sesion = "ses-" + pid
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": pid, "pm": "PM-a", "ticket": ticket,
                                "session": sesion, "status": "pending",
                                "linea": linea}) + "\n")
        with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), "a", encoding="utf-8") as f:
            f.write(sesion + "\n")  # reaped: no ocupa cupo
        datos = {"id": pid, "ticket": ticket, "status": "delivered", "linea": linea}
        if integrada:
            datos["linea_integrada"] = "a" * 40
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def por_ticket(self):
        return {r["ticket"]: r for r in lanzables.lanzables(self.gestion)}

    def escenario_una_linea(self, integrada, linea_t2=None):
        self.filas([self.fila("T1", "pm/a"), self.fila("T2", "pm/b")])
        self.ticket("T1", ["scripts/x.py"])
        self.ticket("T2", ["scripts/x.py"], linea=linea_t2)
        self.linea("a", pm="PM-a")
        self.pedido("ped-t1", "T1", "a", integrada=integrada)

    # --- 1: rojo sin el fix, verde con él ---

    @worktree_fixture.lento("binario `relay lanzables` real"
                            " + diffs de git por línea")
    def test_integrado_en_una_linea_se_encola_en_ella_con_su_dueno(self):
        self.escenario_una_linea(integrada=True, linea_t2="a")
        t2 = self.por_ticket()["T2"]
        self.assertIsNone(t2["motivo"])
        self.assertEqual(t2["pm"], "PM-a")   # la fila decía PM-b
        self.assertEqual(t2["linea"], "a")

    # --- 2: mientras el otro dev corre, espera ---

    def test_sin_integrar_espera_al_ticket_y_nombra_la_linea(self):
        self.escenario_una_linea(integrada=False)
        self.assertEqual(self.por_ticket()["T2"]["motivo"],
                         "espera a T1 en la línea a")

    # --- 3: dos líneas abiertas siguen bloqueando y nombran las líneas ---

    @worktree_fixture.lento("binario `relay lanzables` real"
                            " + diffs de git por línea")
    def test_dos_lineas_abiertas_sigue_bloqueado_y_nombra_las_lineas(self):
        self.filas([self.fila("T1", "pm/a"), self.fila("T3", "pm/b"),
                    self.fila("T2", "pm/b")])
        self.ticket("T1", ["scripts/x.py"])
        self.ticket("T3", ["scripts/y.py"])
        self.ticket("T2", ["scripts/x.py", "scripts/y.py"])
        self.linea("a", pm="PM-a")
        self.linea("b", pm="PM-b")
        self.pedido("ped-t1", "T1", "a", integrada=True)
        self.pedido("ped-t3", "T3", "b", integrada=True)
        motivo = self.por_ticket()["T2"]["motivo"]
        self.assertEqual(motivo, "solapa en líneas abiertas a, b")
        self.assertIn("a", motivo)
        self.assertIn("b", motivo)

    # --- 4: tope de 5 por línea, sin cambiar el tope ---

    def test_linea_en_tope_da_motivo_linea_llena(self):
        self.escenario_una_linea(integrada=True)
        for i in range(2, 6):
            self.ticket(f"TX{i}", [f"scripts/{i}.py"])
            self.pedido(f"ped-tx{i}", f"TX{i}", "a", integrada=True)
        self.assertEqual(self.por_ticket()["T2"]["motivo"], "línea a llena")

    # --- 5: sin choque conserva PM y línea de hoy ---

    def test_sin_choque_conserva_pm_y_linea(self):
        self.filas([self.fila("T2", "pm/b")])
        self.ticket("T2", ["scripts/z.py"], linea="b")
        self.linea("a", pm="PM-a")
        self.linea("b", pm="PM-b")
        t2 = self.por_ticket()["T2"]
        self.assertIsNone(t2["motivo"])
        self.assertEqual(t2["pm"], "PM-b")
        self.assertEqual(t2["linea"], "b")

    # --- 6: el caso «espera» es el mismo caso integrado después ---

    @worktree_fixture.lento("binario `relay lanzables` real"
                            " + diffs de git por línea")
    def test_integrar_desbloquea_en_la_misma_funcion(self):
        self.escenario_una_linea(integrada=False, linea_t2="a")
        self.assertEqual(self.por_ticket()["T2"]["motivo"],
                         "espera a T1 en la línea a")
        self.pedido("ped-t1", "T1", "a", integrada=True)  # sobreescribe el recibo
        t2 = self.por_ticket()["T2"]
        self.assertIsNone(t2["motivo"])
        self.assertEqual((t2["pm"], t2["linea"]), ("PM-a", "a"))

    # --- 7: covered by the Rust drain (RUST-32); polling notice retired ---


if __name__ == "__main__":
    unittest.main()
