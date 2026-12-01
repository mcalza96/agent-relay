"""Candados CUPO-OCIOSO R2 (F1 de LANZAR-AUTO, dueño M-2610).

`lanzables(gestion)` es la UNICA lista de elegibilidad: la usan el aviso de
`check` y el lanzador F2. Bloquean marca «NO lanzar», sin cupo (tope único
MAX_GLOBAL, sin tope por PM desde CUPO-REAL), dependencia abierta,
dependencia abierta, congelamiento, solape con PR abierta/en curso y sin
archivos declarados. `motivo` None = lanzable ya.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import messaging.mailbox as inbox  # noqa: E402
# adapters/opencode al frente: `lanzar` es el núcleo parcheado por el adapter,
# no el de scripts/ (que no define `_reconcile_claims` y rompe módulos después).
import launcher.launch as lanzar  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 23, 12, 0, tzinfo=TZ)
CABECERA = "| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n" \
           "|---|---|---|---|---|---|---|\n"


class CupoOciosoTest(unittest.TestCase):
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
        # PEDIDO-SIN-RECIBO: sin recibo solo cuenta si el dev sigue vivo según
        # el cupo. Los lanzamientos de este fixture son devs vivos (doble del
        # puerto), para que el solape con línea abierta siga siendo el caso
        # vivo; un dev muerto sin recibo se prueba en test_pedido_sin_recibo.
        doble = mock.Mock()
        doble.activas.side_effect = lambda _root, entradas: list(entradas)
        parche = mock.patch.object(lanzar, "_puerto", return_value=doble)
        parche.start()
        self.addCleanup(parche.stop)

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

    def lanzamiento(self, pid, pm="PM-a", ticket="QQ-9", linea=None):
        """Pedido del log con dev vivo según el puerto (sin recibo)."""
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        entry = {"id": pid, "pm": pm, "ticket": ticket,
                 "session": "ses-" + pid, "status": "pending"}
        if linea is not None:
            entry["linea"] = linea
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(entry) + "\n")

    def linea_abierta(self, pid, ticket, linea, pm="PM-a"):
        """Linea abierta con trabajo sin integrar: la fuente del solape."""
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", linea + ".json"), "w",
                  encoding="utf-8") as f:
            json.dump({"linea": linea, "pm": pm, "branch": "pm/" + linea,
                       "status": "open"}, f)
        self.lanzamiento(pid, pm=pm, ticket=ticket, linea=linea)

    def delivery(self, pid, pr=123):
        with open(os.path.join(self.root, ".lanzar", pid + ".delivery"), "w", encoding="utf-8") as f:
            json.dump({"id": pid, "status": "delivered", "pr": pr, "linea": "l-a"}, f)

    def avisos_cupo(self):
        # AVISOS-SOLO-CON-ACCION: el cupo ocioso va al PM del lanzable.
        return [m.text.split("cupo ocioso:", 1)[1]
                for pm in inbox.mailboxes(self.root) if pm != "PO"
                for m in inbox.messages(self.root, pm) if "cupo ocioso:" in m.text]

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
        # cuando QQ-A cierra, QQ-B pasa a ser lanzable sin tocar código
        self.status_filas([self.fila("QQ-A", state="closed"),
                           self.fila("QQ-B", dep="depende: QQ-A")])
        self.assertIsNone({r["ticket"]: r for r in inbox.lanzables(self.gestion)}["QQ-B"]["motivo"])

    def test_marcas_y_solapes_bloquean_con_su_motivo(self):
        self.status_filas([
            self.fila("QQ-1", state="pending (NO lanzar hasta OK dueño)"),
            self.fila("QQ-2"),
            self.fila("QQ-3"),
            self.fila("QQ-4"),  # pending: la fila ya no es la fuente del solape
            self.fila("QQ-9", state="closed"),
        ])
        for t, a in (("QQ-1", "scripts/1.py"), ("QQ-2", "scripts/2.py"),
                     ("QQ-3", "scripts/3.py"), ("QQ-4", "scripts/3.py")):
            self.ticket(t, [a])
        self.ticket("QQ-9", ["scripts/9.py"])
        self.lanzamiento("ped-1", ticket="QQ-9")
        self.delivery("ped-1")  # PR abierta de PM-a sobre scripts/9.py
        self.linea_abierta("ped-4", "QQ-4", "l-4")  # QQ-4: línea abierta, fila pending
        os.makedirs(os.path.join(self.gestion, "decisiones"), exist_ok=True)
        with open(os.path.join(self.gestion, "decisiones", "D.md"), "w", encoding="utf-8") as f:
            f.write("estado: vigente\n\ncongela: scripts/2.py\n")
        motivos = {r["ticket"]: r["motivo"] for r in inbox.lanzables(self.gestion)}
        self.assertEqual(motivos["QQ-1"], "marca «NO lanzar»")
        self.assertIn("congela", motivos["QQ-2"])
        self.assertEqual(motivos["QQ-3"], "espera a QQ-4 en la línea l-4")

    def test_solape_con_pr_abierta_bloquea(self):
        self.status_filas([self.fila("QQ-9", state="closed"), self.fila("QQ-1")])
        self.ticket("QQ-9", ["scripts/x.py"])
        self.ticket("QQ-1", ["scripts/x.py"])
        self.linea_abierta("ped-1", "QQ-9", "l-9")  # antes: PR abierta de PM-a
        self.delivery("ped-1", pr=77)  # el PR sigue en el fixture, ya no gobierna
        motivo = inbox.lanzables(self.gestion)[0]["motivo"]
        self.assertEqual(motivo, "espera a QQ-9 en la línea l-9")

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
