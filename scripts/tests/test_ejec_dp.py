"""Candados EJEC-DP: diagnostico de PM parado + vigilancia, todo en `check`.

Sin el cambio (inbox.py sin `diagnostico`) cada test falla: o la funcion no
existe o `check` no muestra ni avisa nada.
"""
import contextlib
import datetime
import io
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import inbox  # noqa: E402
import umbrales  # noqa: E402 (UMBRALES-UNICO: unico lugar de los dp_*)

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 19, 12, 0, tzinfo=TZ)


def tc_ago(minutes):
    return int(HOY.timestamp() * 1000 - minutes * 60000)


def make_db(path, sessions):
    """sessions: [(sid, tc_ms|None, busy, idle)]."""
    db = sqlite3.connect(path)
    db.executescript(
        "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
        " time_busy int, time_idle int);"
        "create table session_message (session_id text, type text, time_created int, data text);")
    for sid, tc, busy, idle in sessions:
        db.execute("insert into session_v2 values (?,?,?,null,?,?)",
                   (sid, None, "/tmp", busy, idle))
    for sid, tc, _, _ in sessions:
        if tc is not None:
            db.execute("insert into session_message values (?,'assistant',?,?)",
                       (sid, tc, '{"a":1}'))
    db.commit()
    db.close()


def run(argv, env=None):
    out, err, old = io.StringIO(), io.StringIO(), sys.stdin
    sys.stdin = io.StringIO("")
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            with mock.patch.dict(os.environ, env or {}, clear=False):
                code = inbox.main(argv)
    finally:
        sys.stdin = old
    return code, out.getvalue()


STATUS_HEAD = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
               "|---|---|---|---|---|---|---|\n")


class DPTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        with open(os.path.join(self.gestion, "epic-Q", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + STATUS_HEAD
                    + "| QQ-0 base | q | — | closed 2026-11-19 | — | — | 2026-11-19 |\n")
        self.db = os.path.join(self.tmp.name, "opencode.db")

    def tearDown(self):
        self.tmp.cleanup()

    # --- ayudas ---
    def registro(self, **pms):
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({pm: {"id": sid, "harness": "opencode"} for pm, sid in pms.items()}, f)

    def wakes(self, *lineas):
        with open(os.path.join(self.root, ".wakes.log"), "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def diagnostico(self):
        return inbox.diagnostico(self.root, today=HOY, db_path=self.db)

    def estado(self):
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), encoding="utf-8") as f:
            return json.load(f)

    def backdate(self, ticket, minutes):
        st = self.estado()
        st["vigilancia"][ticket]["visto"] = HOY.timestamp() - minutes * 60
        inbox.write_request(os.path.join(self.root, inbox.ESTADO_CHECK), st)

    def fila_stop(self, ticket="QQ-1", motivo="STOP: gate colgado, lo mira PM-a"):
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, encoding="utf-8") as f:
            texto = f.read()
        with open(status, "w", encoding="utf-8") as f:
            f.write(texto + f"| {ticket} algo | q | — | {motivo} | — | — | 2026-11-19 |\n")

    def no_leidos(self, pm):
        return [m for m in inbox.messages(self.root, pm) if m.unread]

    # --- 1. por buzon: ultimo wake, actividad, sin-leer con conteo ---
    def test_buzon_muestra_wake_actividad_y_conteos(self):
        inbox.send(self.root, "PM-a", "PO", "uno", "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(2), 0, 1)])
        self.wakes("2026-11-19 11:58 -0300 PM-a woke ses-A for M-1")
        lineas, flags = self.diagnostico()
        linea = next(line for line in lineas if line.startswith("PM-a:"))
        self.assertIn("woke ses-A for M-1", linea)
        self.assertIn("activa hace 2 min", linea)
        self.assertIn("M-1 (1 wakes)", linea)
        self.assertIn("sin atasco", linea)
        self.assertEqual(flags, [])

    # --- 2. veredicto atasco: inactiva 15+ min Y mismo sin-leer en 3+ wakes ---
    def test_atasco_inactiva_y_repetido(self):
        inbox.send(self.root, "PM-a", "PO", "uno", "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        lineas, flags = self.diagnostico()
        self.assertTrue(any("ATASCO" in line for line in lineas if line.startswith("PM-a:")))
        self.assertEqual(len([f for f in flags if "ATASCO" in f]), 1)

    def test_activa_mas_repetido_no_es_atasco(self):
        inbox.send(self.root, "PM-a", "PO", "uno", "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(2), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        _, flags = self.diagnostico()
        self.assertEqual([f for f in flags if "ATASCO" in f], [])

    def test_inactiva_mas_primer_wake_no_es_atasco(self):
        inbox.send(self.root, "PM-a", "PO", "uno", "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes("2026-11-19 11:58 -0300 PM-a woke ses-A for M-1")
        _, flags = self.diagnostico()
        self.assertEqual([f for f in flags if "ATASCO" in f], [])

    def test_sin_sesion_registrada_no_es_atasco(self):
        inbox.send(self.root, "PM-a", "PO", "uno", "2026-11-19 10:00 -0300")
        make_db(self.db, [])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-X for M-1"
                      for i in range(5)))
        lineas, flags = self.diagnostico()
        linea = next(line for line in lineas if line.startswith("PM-a:"))
        self.assertIn("sin sesion", linea)
        self.assertEqual([f for f in flags if "ATASCO" in f], [])

    def test_umbrales_configurables_en_un_solo_lugar(self):
        # UMBRALES-UNICO: inbox.py no trae dict propio, lee umbrales.leer(root).
        with open(os.path.abspath(inbox.__file__), encoding="utf-8") as f:
            src = f.read()
        self.assertNotRegex(src, r"(?m)^UMBRALES\s*=")
        self.assertIn("umbrales.leer", src)
        self.assertFalse(hasattr(inbox, "UMBRALES"))
        inbox.send(self.root, "PM-a", "PO", "uno", "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        _, flags = self.diagnostico()
        self.assertEqual(len([f for f in flags if "ATASCO" in f]), 1)
        with mock.patch.object(inbox.umbrales, "leer",
                               return_value={**umbrales.POR_DEFECTO,
                                             "dp_atasco_min": 10000}):
            _, flags = self.diagnostico()
        self.assertEqual([f for f in flags if "ATASCO" in f], [])

    # --- 3. vigilancia STOP/reported quietos ---
    def test_stop_30min_solo_po(self):
        self.fila_stop()
        self.diagnostico()
        self.backdate("QQ-1", 40)
        _, flags = self.diagnostico()
        po = self.no_leidos("PO")
        claude = self.no_leidos("claude")
        self.assertEqual(len(po), 1)
        self.assertIn("[bloqueo]", po[0].text)
        self.assertIn("QQ-1", po[0].text)
        self.assertIn("STOP: gate colgado, lo mira PM-a", po[0].text)
        self.assertIn("epic-Q", po[0].text)
        self.assertEqual(claude, [])
        self.assertTrue(any("PO: [bloqueo] QQ-1" in f for f in flags))

    def test_stop_60min_po_y_claude(self):
        self.fila_stop()
        self.diagnostico()
        self.backdate("QQ-1", 70)
        self.diagnostico()
        po = self.no_leidos("PO")
        claude = self.no_leidos("claude")
        self.assertEqual(len(po), 1)  # el nivel PO no se duplica
        self.assertEqual(len(claude), 1)
        self.assertIn("QQ-1", claude[0].text)

    def test_ticket_movido_no_avisa(self):
        self.fila_stop()
        self.diagnostico()
        self.backdate("QQ-1", 70)
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, encoding="utf-8") as f:
            texto = f.read()
        with open(status, "w", encoding="utf-8") as f:
            f.write(texto.replace("STOP: gate colgado", "STOP: gate colgado (avanza)"))
        _, flags = self.diagnostico()
        self.assertEqual(self.no_leidos("PO"), [])
        self.assertEqual(self.no_leidos("claude"), [])
        self.assertEqual(flags, [])

    def test_aviso_no_se_repite(self):
        self.fila_stop()
        self.diagnostico()
        self.backdate("QQ-1", 40)
        self.diagnostico()
        self.assertEqual(len(self.no_leidos("PO")), 1)
        _, flags = self.diagnostico()
        self.assertEqual(len(self.no_leidos("PO")), 1)
        self.assertEqual(flags, [])

    # --- 4. enjambre ocioso ---
    def _pendiente(self):
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, encoding="utf-8") as f:
            texto = f.read()
        with open(status, "w", encoding="utf-8") as f:
            f.write(texto + "| QQ-9 algo | q | — | pending 2026-11-19 | — | — | 2026-11-19 |\n")

    def test_enjambre_ocioso_avisa_con_minutos_y_lista(self):
        self._pendiente()
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(15), 0, 1)])
        _, flags = self.diagnostico()
        po = self.no_leidos("PO")
        self.assertEqual(len(po), 1)
        self.assertIn("enjambre ocioso", po[0].text)
        self.assertIn("15 min", po[0].text)
        self.assertIn("QQ-9", po[0].text)
        self.assertTrue(any("enjambre ocioso" in f for f in flags))

    def test_enjambre_con_dev_corriendo_no_avisa(self):
        self._pendiente()
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(15), 0, 1),
                          ("ses-dev", tc_ago(1), 5, 1)])
        os.makedirs(os.path.join(self.root, ".lanzar"))
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"pm": "PM-a", "ticket": "QQ-9",
                                "session": "ses-dev"}) + "\n")
        _, flags = self.diagnostico()
        self.assertEqual(self.no_leidos("PO"), [])
        self.assertEqual([f for f in flags if "enjambre" in f], [])

    def test_enjambre_sin_pendientes_no_avisa(self):
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(15), 0, 1)])
        _, flags = self.diagnostico()
        self.assertEqual(self.no_leidos("PO"), [])
        self.assertEqual([f for f in flags if "enjambre" in f], [])

    def test_enjambre_no_se_repite(self):
        self._pendiente()
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(15), 0, 1)])
        self.diagnostico()
        self.assertEqual(len(self.no_leidos("PO")), 1)
        _, flags = self.diagnostico()
        self.assertEqual(len(self.no_leidos("PO")), 1)
        self.assertEqual(flags, [])

    # --- 5. lanzables sin choque ---
    def _status_lanzables(self):
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + STATUS_HEAD
                    + "| QQ-0 base | q | — | closed 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-1 libre | q | QQ-0 | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-2 atada | q | QQ-9 | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-9 abierta | q | — | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-3 curso | q | — | in progress 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-4 choque | q | QQ-0 | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-5 sinfiles | q | QQ-0 | pending 2026-11-19 | — | — | 2026-11-19 |\n")

    def _ticket(self, ticket, files=None):
        cuerpo = f"# {ticket}\n\nEpic Q · Depends on: —\n"
        if files is None:
            cuerpo += "\n## Tasks\n\nNada.\n"
        elif not files:
            cuerpo += "\n## Files\n\nSin archivos (prosa, no rutas).\n"
        else:
            cuerpo += "\n## Files\n\n" + "".join(f"- `{p}`.\n" for p in files)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                   "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def test_lanzables_libre_listado_choque_y_dep_no(self):
        self._status_lanzables()
        inbox.send(self.root, "PM-a", "PO", "hola", "2026-11-19 10:00 -0300")
        self._ticket("QQ-1", ["scripts/a.py"])
        self._ticket("QQ-2", ["scripts/b.py"])
        self._ticket("QQ-3", ["scripts/x.py"])
        self._ticket("QQ-4", ["scripts/x.py"])
        self._ticket("QQ-5", [])
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(1), 0, 1)])  # activa: sin ruido de enjambre
        lineas, _ = self.diagnostico()
        lanz = [line for line in lineas if line.startswith("lanzable sin choque:")]
        texto = "\n".join(lanz)
        self.assertIn("QQ-1", texto)  # dep cerrada, sin choque
        self.assertIn("QQ-5", texto)  # sin archivos declarados, igual lista
        self.assertIn("sin archivos declarados", texto)
        self.assertNotIn("QQ-2", texto)  # depende de QQ-9 abierta
        self.assertNotIn("QQ-4", texto)  # choca con QQ-3 en curso
        po = self.no_leidos("PO")
        self.assertEqual(len(po), 1)
        self.assertIn("[aviso] lanzables sin choque", po[0].text)
        self.assertIn("QQ-1", po[0].text)

    def test_cli_check_muestra_diagnostico(self):
        inbox.send(self.root, "PM-a", "PO", "uno", "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        code, out = run(["check", self.root], {"OPENCODE_DB": self.db})
        self.assertEqual(code, 1)
        self.assertIn("PM-a: ultimo wake:", out)
        self.assertIn("M-1 (3 wakes)", out)
        self.assertIn("FLAG PM-a: ATASCO", out)


if __name__ == "__main__":
    unittest.main()
