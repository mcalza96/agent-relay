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
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import inbox  # noqa: E402
import umbrales  # noqa: E402
import wake_nucleo  # noqa: E402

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

    def linea(self, nombre, status="open", pm="PM-a"):
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        datos = {"linea": nombre, "pm": pm, "branch": "pm/" + nombre,
                 "status": status}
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

    def avisos_cupo(self):
        return [m.text.split("cupo ocioso:", 1)[1]
                for m in inbox.messages(self.root, "PO") if "cupo ocioso:" in m.text]

    # --- candados SOLAPE-POR-LINEA (rojo antes del fix, verde después) ---

    def test_fila_in_progress_sin_linea_ni_pedido_no_frena(self):
        self.status_filas([self.fila("QQ-A"), self.fila("QQ-B", state="in progress")])
        for t in ("QQ-A", "QQ-B"):
            self.ticket(t, ["scripts/a.py"])
        self.assertIsNone(self.motivos()["QQ-A"])

    def test_linea_abierta_con_trabajo_sin_integrar_frena_aunque_fila_pending(self):
        self.status_filas([self.fila("QQ-A"), self.fila("QQ-B")])
        for t in ("QQ-A", "QQ-B"):
            self.ticket(t, ["scripts/a.py"])
        self.linea("l-b")
        self.lanzamiento("ped-b", ticket="QQ-B", linea="l-b")
        self.delivery("ped-b")  # entrega sin integrar, sin PR
        self.assertEqual(self.motivos()["QQ-A"], "espera a QQ-B en la línea l-b")

    def test_pr_sin_linea_abierta_ya_no_frena(self):
        self.status_filas([self.fila("QQ-9", state="closed"), self.fila("QQ-1")])
        self.ticket("QQ-9", ["scripts/x.py"])
        self.ticket("QQ-1", ["scripts/x.py"])
        self.lanzamiento("ped-1", ticket="QQ-9")
        self.delivery("ped-1", pr=77)
        self.assertIsNone(self.motivos()["QQ-1"])

    def test_linea_cerrada_no_frena(self):
        self.status_filas([self.fila("QQ-A"), self.fila("QQ-B")])
        for t in ("QQ-A", "QQ-B"):
            self.ticket(t, ["scripts/a.py"])
        self.linea("l-b", status="closed")
        self.lanzamiento("ped-b", ticket="QQ-B", linea="l-b")
        self.delivery("ped-b", pr=77, integrada=True)
        self.assertIsNone(self.motivos()["QQ-A"])

    def test_linea_abierta_ya_entera_en_main_no_frena(self):
        # LINEA-EN-MAIN (2026-11-26): las PRs mergeadas a mano dejaban la línea open
        # y bloqueaban 6 tickets por solape; una línea ya en main no frena.
        from unittest import mock
        self.status_filas([self.fila("QQ-A"), self.fila("QQ-B")])
        for t in ("QQ-A", "QQ-B"):
            self.ticket(t, ["scripts/a.py"])
        self.linea("l-b")
        self.lanzamiento("ped-b", ticket="QQ-B", linea="l-b")
        self.delivery("ped-b")
        with mock.patch.object(inbox, "_linea_en_main", return_value="f" * 40):
            self.assertIsNone(self.motivos()["QQ-A"])

    # --- resto de razones: igual que antes, 1:1 ---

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

    def test_sin_archivos_declarados_bloquea(self):
        self.status_filas([self.fila("QQ-1")])
        self.ticket("QQ-1", [])
        self.assertEqual(self.motivos()["QQ-1"], "sin archivos declarados")

    def test_sin_cupo_bloquea_y_sin_aviso(self):
        self.status_filas([self.fila("QQ-1", updated=self.hace(11))])
        self.ticket("QQ-1", ["scripts/a.py"])
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            for i in range(wake_nucleo.MAX_GLOBAL):
                f.write(json.dumps({"id": f"p{i}", "pm": "PM-x", "ticket": "T-x",
                                    "session": f"s{i}", "status": "pending",
                                    "title": f"dev T-x [p{i}]"}) + "\n")
        self.assertEqual(inbox.lanzables(self.gestion)[0]["motivo"], "sin cupo")
        inbox.diagnostico(self.root, today=HOY)
        self.assertEqual(self.avisos_cupo(), [])
        os.remove(os.path.join(self.root, ".lanzar", "log"))
        inbox.diagnostico(self.root, today=HOY)
        self.assertEqual(len(self.avisos_cupo()), 1)

    def test_aviso_lista_solo_motivo_none_con_quietud_mayor_al_umbral(self):
        self.status_filas([self.fila("QQ-1", updated=self.hace(11)),
                           self.fila("QQ-2", updated=self.hace(5))])
        self.ticket("QQ-1", ["scripts/a.py"])
        self.ticket("QQ-2", ["scripts/b.py"])
        inbox.diagnostico(self.root, today=HOY)
        self.assertEqual(len(self.avisos_cupo()), 1)
        self.assertIn("QQ-1", self.avisos_cupo()[0])
        self.assertNotIn("QQ-2", self.avisos_cupo()[0])
        inbox.diagnostico(self.root, today=HOY)
        self.assertEqual(len(self.avisos_cupo()), 1)  # un aviso por período

    def test_check_y_f2_usan_la_misma_funcion(self):
        self.status_filas([self.fila("ZZ-1", updated=self.hace(11))])
        self.ticket("ZZ-1", ["scripts/z.py"])
        original, llamadas = inbox.lanzables, []

        def falso(gestion):
            llamadas.append(gestion)
            return [{"ticket": "ZZ-1", "pm": "PM-a", "files": ["scripts/z.py"],
                     "motivo": None}]

        inbox.lanzables = falso
        try:
            lineas, _ = inbox.diagnostico(self.root, today=HOY)
        finally:
            inbox.lanzables = original
        self.assertEqual(llamadas, [self.gestion])
        self.assertTrue(any("lanzable: ZZ-1" in l for l in lineas))
        self.assertEqual(len(self.avisos_cupo()), 1)

    def test_umbral_sale_de_umbrales(self):
        self.status_filas([self.fila("QQ-1", updated=self.hace(11))])
        self.ticket("QQ-1", ["scripts/a.py"])
        original = umbrales.leer
        umbrales.leer = lambda root=None: dict(original(root), cupo_ocioso_min=10000)
        try:
            inbox.diagnostico(self.root, today=HOY)
        finally:
            umbrales.leer = original
        self.assertEqual(self.avisos_cupo(), [])


if __name__ == "__main__":
    unittest.main()
