"""Candados PM-SIGUE-CON-PR: con PR en revision se congela la linea, no el trabajo.

Unitarios puros: sin git, sin procesos (tempdirs + archivos y un doble de
`_devs_corriendo`). El guard de `scripts/tests/__init__.py` los hace fallar si
lanzan un proceso real.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest

from integracion import integracion  # noqa: E402  # RUST-52
import worktree_fixture  # noqa: E402  # RUST-52
from unittest import mock

import messaging.mailbox as inbox  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 19, 12, 0, tzinfo=TZ)
STATUS_HEAD = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
               "|---|---|---|---|---|---|---|\n")


class PMSigueConPRTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        with open(os.path.join(self.gestion, "epic-Q", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + STATUS_HEAD
                    + "| QQ-0 base | pm/a | - | closed 2026-11-19 | - | - | 2026-11-19 |\n")
        parche = mock.patch.object(inbox, "_devs_corriendo", return_value={})
        self.doble_devs = parche.start()
        self.addCleanup(parche.stop)

    def tearDown(self):
        self.tmp.cleanup()

    # --- ayudas (solo archivos, sin procesos) ---
    def fila(self, ticket, lane="pm/a", dep="-", estado="pending 2026-11-19",
             updated="2026-11-19"):
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, encoding="utf-8") as f:
            texto = f.read()
        with open(status, "w", encoding="utf-8") as f:
            f.write(texto + f"| {ticket} algo | {lane} | {dep} | {estado} "
                    + f"| - | - | {updated} |\n")

    def ticket(self, ticket, files):
        cuerpo = f"# {ticket}\n\nEpic Q\n\n## Files\n"
        cuerpo += "".join(f"- `{p}`.\n" for p in files)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def entrega_pr(self, did, pm, ticket, pr=5):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": did, "pm": pm, "ticket": ticket}) + "\n")
        with open(os.path.join(self.root, ".lanzar", did + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": did, "status": "delivered", "pr": pr, "pr_head": "abc123"}, f)

    def linea_abierta(self, did, pm, ticket, linea):
        """Linea abierta con trabajo sin integrar: reemplazo 1:1 del PR."""
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": did, "pm": pm, "ticket": ticket,
                                "linea": linea}) + "\n")
        with open(os.path.join(self.root, ".lanzar", did + ".delivery"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": did, "status": "delivered", "linea": linea}, f)
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", linea + ".json"), "w",
                  encoding="utf-8") as f:
            json.dump({"linea": linea, "pm": pm, "branch": "pm/" + linea,
                       "status": "open"}, f)

    def diagnostico(self):
        return inbox.diagnostico(self.root, today=HOY)

    # --- candado 1: PM con PR abierto y sin devs aparece libre ---
    def test_pm_con_pr_y_sin_devs_es_libre(self):
        libres = inbox._pms_libres(self.root, None)
        self.assertEqual(libres, [])
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.entrega_pr("QQ-9--PM-a--20261119120000-1", "PM-a", "QQ-9")
        self.assertEqual(inbox._pms_libres(self.root, None), ["PM-a"])

    def test_pm_con_dev_corriendo_sigue_libre(self):
        # CUPO-REAL (dueño 2026-11-23): sin tope por PM, un dev corriendo no
        # ocupa al PM (antes: no era libre).
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.assertEqual(inbox._pms_libres(self.root, None), ["PM-a"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_ticket_sin_choque_con_pr_es_lanzable(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.ticket("QQ-9", ["scripts/z.py"])
        self.entrega_pr("QQ-9--PM-a--20261119120000-1", "PM-a", "QQ-9")
        lineas, _ = self.diagnostico()
        self.assertTrue(any("lanzable: QQ-1" in line for line in lineas))

    # --- candado 2: ticket que toca un archivo del PR abierto no es lanzable ---
    def test_ticket_con_choque_con_pr_no_es_lanzable(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.ticket("QQ-9", ["scripts/a.py"])
        self.linea_abierta("QQ-9--PM-a--20261119120000-1", "PM-a", "QQ-9", "l-9")
        lineas, _ = self.diagnostico()
        self.assertFalse(any("lanzable: QQ-1" in line for line in lineas))

    def test_choque_con_pr_es_por_linea(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        inbox.send(self.root, "PM-b", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", lane="pm/a", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.fila("QQ-2", lane="pm/b", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-2", ["scripts/a.py"])
        self.ticket("QQ-9", ["scripts/a.py"])
        self.linea_abierta("QQ-9--PM-a--20261119120000-1", "PM-a", "QQ-9", "l-9")
        lineas, _ = self.diagnostico()
        texto = "\n".join(lineas)
        self.assertNotIn("lanzable: QQ-1", texto)
        # Antes el PR era del PM-a y QQ-2 (pm/b) quedaba libre: solape por PR
        # por línea de PM. Ahora el solape sale de los Files de QQ-9 en línea
        # abierta y alcanza a cualquier fila que toque esos Files, también QQ-2.
        self.assertNotIn("lanzable: QQ-2", texto)


if __name__ == "__main__":
    unittest.main()
