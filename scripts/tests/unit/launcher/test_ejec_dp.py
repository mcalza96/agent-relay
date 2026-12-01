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

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from integracion import integracion  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
# adapters/opencode al frente: `lanzar` es el núcleo parcheado por el adapter,
# no el de scripts/ (que no define `_reconcile_claims` y rompe módulos después).
import launcher.launch as lanzar  # noqa: E402
import unit.messaging.test_inbox as test_inbox  # noqa: E402  (doble del puerto; test_inbox se movió a unit/messaging/)
import core.thresholds as umbrales  # noqa: E402 (UMBRALES-UNICO: unico lugar de los dp_*)
import worktree_fixture  # noqa: E402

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
                    + "| QQ-0 base | pm/a | — | closed 2026-11-19 | — | — | 2026-11-19 |\n")
        self.db = os.path.join(self.tmp.name, "opencode.db")
        test_inbox.patch_puerto(self, self.db)
        # PEDIDO-SIN-RECIBO: sin recibo solo cuenta si el dev sigue vivo según
        # el cupo. Los lanzamientos de este fixture son devs vivos (doble del
        # puerto), para que el choque de línea abierta siga siendo el caso vivo;
        # un dev muerto sin recibo se prueba en test_pedido_sin_recibo.
        doble = mock.Mock()
        doble.activas.side_effect = lambda _root, entradas: list(entradas)
        parche = mock.patch.object(lanzar, "_puerto", return_value=doble)
        parche.start()
        self.addCleanup(parche.stop)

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
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', "2026-11-19 10:00 -0300")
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
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        lineas, flags = self.diagnostico()
        self.assertTrue(any("ATASCO" in line for line in lineas if line.startswith("PM-a:")))
        self.assertEqual(len([f for f in flags if "ATASCO" in f]), 1)

    def test_activa_mas_repetido_no_es_atasco(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(2), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        _, flags = self.diagnostico()
        self.assertEqual([f for f in flags if "ATASCO" in f], [])

    def test_inactiva_mas_primer_wake_no_es_atasco(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes("2026-11-19 11:58 -0300 PM-a woke ses-A for M-1")
        _, flags = self.diagnostico()
        self.assertEqual([f for f in flags if "ATASCO" in f], [])

    def test_sin_sesion_registrada_no_es_atasco(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', "2026-11-19 10:00 -0300")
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
        # ESTRUCTURA-CORTE-INBOX: los umbrales se leen en watch.py (y en
        # opportunities.py), nunca se definen como dict propio en el buzón.
        with open(os.path.join(os.path.dirname(inbox.__file__), "watch.py"), encoding="utf-8") as f:
            watch_src = f.read()
        self.assertNotRegex(watch_src, r"(?m)^UMBRALES\s*=")
        self.assertIn("umbrales.leer", watch_src)
        self.assertFalse(hasattr(inbox, "UMBRALES"))
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', "2026-11-19 10:00 -0300")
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

    # --- 5. oportunidades, item 1: lanzables (PO-PROACTIVO) ---
    def _status_lanzables(self):
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + STATUS_HEAD
                    + "| QQ-0 base | pm/a | — | closed 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-1 libre | pm/a | QQ-0 | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-2 atada | pm/a | QQ-9 | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-9 abierta | pm/a | — | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-3 linea | pm/a | — | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-4 choque | pm/a | QQ-0 | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-5 sinfiles | pm/a | QQ-0 | pending 2026-11-19 | — | — | 2026-11-19 |\n")

    def linea_abierta(self, ticket, linea):
        """Linea abierta con pedido vivo (doble del puerto): la fuente del solape."""
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", linea + ".json"), "w",
                  encoding="utf-8") as f:
            json.dump({"linea": linea, "pm": "PM-a", "branch": "pm/" + linea,
                       "status": "open"}, f)
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": "ped-" + ticket, "pm": "PM-a", "ticket": ticket,
                                "session": "ses-" + ticket, "status": "pending",
                                "linea": linea}) + "\n")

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
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self._ticket("QQ-1", ["scripts/a.py"])
        self._ticket("QQ-2", ["scripts/b.py"])
        self._ticket("QQ-3", ["scripts/x.py"])
        self._ticket("QQ-4", ["scripts/x.py"])
        self._ticket("QQ-5", [])
        self.linea_abierta("QQ-3", "l-3")  # antes: QQ-3 «in progress» por texto de fila
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(1), 0, 1)])  # activa: sin ruido de enjambre
        lineas, _ = self.diagnostico()
        lanz = [line for line in lineas if line.startswith("oportunidad:")]
        texto = "\n".join(lanz)
        self.assertIn("lanzable: QQ-1", texto)  # dep cerrada, sin choque
        self.assertIn("python3 scripts/relay.py inbox lanzar", texto)
        self.assertIn("--pm PM-a --ticket QQ-1", texto)
        self.assertIn("sin archivos declarados: QQ-5", texto)  # se lista, no lanzable
        self.assertNotIn("lanzable: QQ-5", texto)
        self.assertNotIn("QQ-2", texto)  # depende de QQ-9 abierta
        self.assertNotIn("QQ-4", texto)  # choca con QQ-3 en curso
        # AVISOS-SOLO-CON-ACCION: el lanzable va a su PM; al PO solo lo que
        # pide decisión (aquí, los tickets sin archivos declarados).
        self.assertTrue(any("lanzable: QQ-1" in m.text for m in self.no_leidos("PM-a")))
        po = self.no_leidos("PO")
        self.assertEqual(len(po), 1)
        self.assertIn("[oportunidades]", po[0].text)
        self.assertIn("sin archivos declarados", po[0].text)

    def test_cli_check_muestra_diagnostico(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(20), 0, 1)])
        self.wakes(*(f"2026-11-19 11:{10 + i:02d} -0300 PM-a woke ses-A for M-1"
                      for i in range(3)))
        code, out = run(["check", self.root], {"OPENCODE_DB": self.db})
        self.assertEqual(code, 1)
        self.assertIn("PM-a: ultimo wake:", out)
        self.assertIn("M-1 (3 wakes)", out)
        self.assertIn("FLAG PM-a: ATASCO", out)


@integracion
@worktree_fixture.lento('git real del fixture: clonar, commit y merge en la vigilancia de oportunidades')
class OportunidadesTest(unittest.TestCase):
    """Candados PO-PROACTIVO: cada tipo dispara, lista igual no reenvia,
    lista vacia no envia nada, umbral desde umbrales.json."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        with open(os.path.join(self.gestion, "epic-Q", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + STATUS_HEAD
                    + "| QQ-0 base | pm/a | - | closed 2026-11-19 | - | - | 2026-11-19 |\n")
        self.db = os.path.join(self.tmp.name, "opencode.db")
        test_inbox.patch_puerto(self, self.db)

    def tearDown(self):
        self.tmp.cleanup()

    def fila(self, ticket, lane="pm/a", dep="-", estado="pending 2026-11-19",
             updated="2026-11-19"):
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, encoding="utf-8") as f:
            texto = f.read()
        with open(status, "w", encoding="utf-8") as f:
            f.write(texto + f"| {ticket} algo | {lane} | {dep} | {estado} "
                    + f"| - | - | {updated} |\n")

    def ticket(self, ticket, files=None):
        cuerpo = f"# {ticket}\n\nEpic Q\n"
        if files is None:
            cuerpo += "\n## Tasks\n\nNada.\n"
        elif not files:
            cuerpo += "\n## Files\n\nSin archivos (prosa, no rutas).\n"
        else:
            cuerpo += "\n## Files\n" + "".join(f"- `{p}`.\n" for p in files)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def registro(self, **pms):
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({pm: {"id": sid, "harness": "opencode"} for pm, sid in pms.items()}, f)

    def diagnostico(self):
        return inbox.diagnostico(self.root, today=HOY, db_path=self.db)

    def no_leidos(self, pm):
        return [m for m in inbox.messages(self.root, pm) if m.unread]

    def encargos_lanzables(self, pm="PM-a"):
        # AVISOS-SOLO-CON-ACCION: «lanzable» y «ocioso» son dos hechos distintos.
        return [m for m in self.no_leidos(pm) if "lanzable:" in m.text]

    def estado(self):
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), encoding="utf-8") as f:
            return json.load(f)

    def repo(self):
        d = os.path.join(self.tmp.name, "app")
        worktree_fixture.repo_base.clonar(d)
        self.addCleanup(worktree_fixture.cleanup, d)

        def ejecutar(*args):
            """Git del fixture, nunca `subprocess` ni un helper llamado `git`."""
            return worktree_fixture.repo_base.ejecutar(d, *args)
        return d, ejecutar

    def linea(self, nombre, repo, rama, base, pm="PM-a"):
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", nombre + ".json"), "w",
                   encoding="utf-8") as f:
            json.dump({"id": f"linea-{nombre}", "linea": nombre, "pm": pm,
                       "project": repo, "branch": rama, "base": base,
                       "status": "open"}, f)

    def entrega(self, did, pm, ticket, pr=None, hace_min=40, linea=None):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        registro = {"id": did, "pm": pm, "ticket": ticket}
        if linea is not None:
            registro["linea"] = linea
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(registro) + "\n")
        datos = {"id": did, "status": "delivered"}
        if pr is not None:
            datos.update(pr=pr, pr_head="abc123")
        path = os.path.join(self.root, ".lanzar", did + ".delivery")
        with open(path, "w", encoding="utf-8") as f:
            json.dump(datos, f)
        viejo = HOY.timestamp() - hace_min * 60
        os.utime(path, (viejo, viejo))
        if linea is not None:
            os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
            with open(os.path.join(self.root, ".lineas", linea + ".json"), "w",
                      encoding="utf-8") as f:
                json.dump({"linea": linea, "pm": pm, "branch": "pm/" + linea,
                           "status": "open"}, f)

    # candado 1: cada uno de los 4 tipos dispara el aviso
    def test_los_4_tipos_disparan(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        d, ejecutar = self.repo()
        base = ejecutar("rev-parse", "HEAD")
        ejecutar("checkout", "-b", "pm/x")
        with open(os.path.join(d, "g.txt"), "w") as f:
            f.write("b\n")
        ejecutar("add", ".")
        ejecutar("commit", "-m", "trabajo")
        ejecutar("checkout", "main")
        ejecutar("merge", "--no-ff", "pm/x", "-m", "integra")
        self.linea("x", d, "pm/x", base)
        self.fila("QQ-7", estado="reported 2026-11-19 11:30 -0300",
                  updated="2026-11-19 11:30 -0300")
        self.fila("QQ-8", dep="QQ-D")
        self.fila("QQ-D", estado="dropped 2026-11-19 (sin salida)")
        lineas, flags = self.diagnostico()
        texto = "\n".join(lineas)
        self.assertIn("lanzable: QQ-1", texto)
        self.assertNotIn("cierre pendiente", texto)  # LINEA-DERIVADA punto 3: ya no se avisa el cierre manual
        self.assertNotIn("--integrado", texto)  # sin comando de cierre manual que citar
        self.assertNotIn("espera: QQ-7", texto)  # LINEA-QUIETA: bucle «reported hace» borrado
        self.assertIn("traba: QQ-8", texto)
        self.assertTrue(any("lanzable: QQ-1" in m.text for m in self.no_leidos("PM-a")))
        po = self.no_leidos("PO")
        self.assertEqual(len(po), 1)
        self.assertTrue(po[0].text.startswith("[oportunidades] (2):"))
        self.assertIn("traba: QQ-8", po[0].text)
        # DEPENDENCIA-DROPPED: QQ-D `dropped` ya no bloquea a QQ-8, que pasa a
        # competir por archivos; el aviso de traba de R2 se conserva igual.
        # AVISOS-SOLO-CON-ACCION: el lanzable QQ-1 ya no va al PO (criterio 1).
        self.assertIn("sin archivos declarados: QQ-8", po[0].text)
        self.assertNotIn("lanzable: QQ-1", po[0].text)
        self.assertEqual(len([f for f in flags if "[oportunidades]" in f]), 1)

    # candado 2: una lista igual no reenvia
    def test_lista_igual_no_reenvia(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.diagnostico()
        self.assertEqual(len(self.no_leidos("PO")), 0)
        self.assertEqual(len(self.encargos_lanzables()), 1)
        _, flags = self.diagnostico()
        self.assertEqual(len(self.encargos_lanzables()), 1)
        self.assertEqual([f for f in flags if "[oportunidades]" in f], [])

    # AVISO-ACCIONABLE: la lista que gana un ítem manda solo ese ítem.
    def test_lista_que_gana_item_manda_solo_ese_item(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.diagnostico()
        self.fila("QQ-2", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-2", ["scripts/b.py"])
        self.diagnostico()
        self.assertEqual(self.no_leidos("PO"), [])
        en_pm = self.encargos_lanzables()
        self.assertEqual(len(en_pm), 2)
        self.assertTrue(any("lanzable: QQ-1" in m.text and "QQ-2" not in m.text
                            for m in en_pm))
        self.assertTrue(any("lanzable: QQ-2" in m.text and "QQ-1" not in m.text
                            for m in en_pm))

    # candado F1: dos barridos seguidos con la misma lista y minutos
    # distintos dejan UN solo mensaje (firma estable por clave, no por texto)
    def test_firma_estable_entre_barridos(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")  # item lanzable: firma ya no la daba «espera: reported»
        self.ticket("QQ-1", ["scripts/a.py"])
        self.fila("QQ-7", estado="reported 2026-11-19 11:30 -0300",
                  updated="2026-11-19 11:30 -0300")
        inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        firma1 = self.estado()["oportunidades"]["firma"]
        self.assertEqual(len(self.encargos_lanzables()), 1)
        mas_tarde = HOY + datetime.timedelta(minutes=5)
        _, flags = inbox.diagnostico(self.root, today=mas_tarde, db_path=self.db)
        self.assertEqual(self.estado()["oportunidades"]["firma"], firma1)
        self.assertEqual(len(self.encargos_lanzables()), 1)
        self.assertEqual([f for f in flags if "[oportunidades]" in f], [])

    # F2: el item de PR registrado pide avisar a claude (el PO no mergea)
    def test_pr_registrado_avisa_a_claude(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.entrega("QQ-9--PM-a--20261119110000-1", "PM-a", "QQ-9", pr=5,
                     hace_min=40)
        lineas, _ = self.diagnostico()
        items = [l for l in lineas if "PR #5" in l]
        self.assertEqual(len(items), 1)
        self.assertIn("avisa a claude", items[0])
        self.assertNotIn("mergear", "\n".join(lineas))

    # candado 3: una lista vacia no envia nada
    def test_lista_vacia_no_envia(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(2), 0, 1)])
        lineas, flags = self.diagnostico()
        self.assertIn("oportunidades: ninguna", lineas)
        self.assertEqual(self.no_leidos("PO"), [])
        self.assertEqual(flags, [])

    # candado 4: el umbral sale de umbrales.json
    def test_umbral_desde_umbrales(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-7", estado="reported 2026-11-19 11:30 -0300",
                  updated="2026-11-19 11:30 -0300")
        lineas, _ = self.diagnostico()
        self.assertFalse(any("espera: QQ-7" in line for line in lineas))
        with mock.patch.object(inbox.umbrales, "leer",
                               return_value={**umbrales.POR_DEFECTO,
                                             "po_espera_min": 10000}):
            lineas2, flags2 = inbox.diagnostico(self.root, today=HOY, db_path=self.db)
        self.assertFalse(any("espera: QQ-7" in line for line in lineas2))
        self.assertEqual([f for f in flags2 if "[oportunidades]" in f], [])

    def test_pm_con_pr_registrado_sigue_libre(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.entrega("QQ-9--PM-a--20261119120000-1", "PM-a", "QQ-9", pr=5)
        lineas, _ = self.diagnostico()
        self.assertTrue(any("lanzable: QQ-1" in line for line in lineas))

    def test_pm_con_pr_registrado_bloquea_choque_con_sus_archivos(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.ticket("QQ-9", ["scripts/a.py"])
        self.entrega("QQ-9--PM-a--20261119120000-1", "PM-a", "QQ-9", linea="l-9")
        lineas, _ = self.diagnostico()
        self.assertFalse(any("lanzable: QQ-1" in line for line in lineas))

    def test_pm_con_dev_corriendo_sigue_lanzable(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(2), 5, 1)])
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"pm": "PM-a", "ticket": "QQ-1",
                                "session": "ses-A"}) + "\n")
        lineas, _ = self.diagnostico()
        # CUPO-REAL (dueño 2026-11-23): sin tope por PM, el dev en vuelo no
        # bloquea el ticket siguiente (antes: no era lanzable).
        self.assertTrue(any("lanzable: QQ-1" in line for line in lineas))

    def test_traba_solo_si_dependencia_murio(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.fila("QQ-2", estado="open 2026-11-19", dep="QQ-9")
        self.ticket("QQ-2", ["scripts/b.py"])
        self.fila("QQ-9", estado="open 2026-11-19")
        self.ticket("QQ-9", ["scripts/c.py"])
        self.fila("QQ-8", dep="QQ-D")
        self.fila("QQ-D", estado="dropped 2026-11-19 (sin salida)")
        lineas, _ = self.diagnostico()
        texto = "\n".join(lineas)
        self.assertIn("lanzable: QQ-1", texto)
        self.assertNotIn("traba: QQ-1", texto)
        self.assertNotIn("QQ-2", texto)
        self.assertIn("traba: QQ-8", texto)

    def test_cierre_solo_si_mergeado(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        d, ejecutar = self.repo()
        base = ejecutar("rev-parse", "HEAD")
        ejecutar("checkout", "-b", "pm/y")
        with open(os.path.join(d, "g.txt"), "w") as f:
            f.write("b\n")
        ejecutar("add", ".")
        ejecutar("commit", "-m", "trabajo")
        ejecutar("checkout", "main")
        self.linea("y", d, "pm/y", base)
        ejecutar("checkout", "-b", "pm/z", "main")
        self.linea("z", d, "pm/z", base)
        lineas, flags = self.diagnostico()
        self.assertFalse(any("cierre pendiente" in line for line in lineas))
        self.assertEqual([f for f in flags if "[oportunidades]" in f], [])

    def test_plazo_vencido_tras_dos_avisos(self):
        self.fila("QQ-1", estado="STOP: gate colgado, lo mira PM-a")
        self.diagnostico()
        st = self.estado()
        st["vigilancia"]["QQ-1"]["visto"] = HOY.timestamp() - 70 * 60
        inbox.write_request(os.path.join(self.root, inbox.ESTADO_CHECK), st)
        self.diagnostico()
        lineas, flags = self.diagnostico()
        self.assertTrue(any("plazo vencido: QQ-1" in line for line in lineas))
        po = self.no_leidos("PO")
        self.assertEqual(len(po), 2)
        self.assertIn("[oportunidades]", po[1].text)
        self.assertTrue(any("[oportunidades]" in f for f in flags))


class DeudaTLauncherTest(unittest.TestCase):
    """Candado 1 del ticket: la deuda T de los 7 archivos de launcher está saldada."""

    def test_frontera_sin_deuda_ni_violaciones_t_en_launcher(self):
        # Higiene del repo, no comportamiento (familia de
        # `test_cabeceras_sin_path_ni_modules`). Sin sys.path/sys.modules en la
        # cabecera: stdlib y rutas del árbol, resueltas aquí en el cuerpo.
        import importlib.util
        from pathlib import Path

        raiz = Path(__file__).resolve().parents[4]
        tabla = raiz / "scripts" / "frontera.txt"
        nombres = {
            "test_carga_maquina.py",
            "test_ejec_dp.py",
            "test_lanzar.py",
            "test_lanzar_auto.py",
            "test_lanzar_puerto.py",
            "test_lanzar_sesion.py",
            "test_lanzar_sin_guard.py",
        }
        lineas_t = [linea for linea in tabla.read_text(encoding="utf-8").splitlines()
                    if linea.startswith("T") and any(n in linea for n in nombres)]
        espec = importlib.util.spec_from_file_location(
            "_frontera_launcher", str(raiz / "scripts/gate/boundary.py"))
        frontera = importlib.util.module_from_spec(espec)
        espec.loader.exec_module(frontera)
        violaciones = set()
        for nombre in sorted(nombres):
            for ruta in (raiz / "scripts" / "tests").rglob(nombre):
                rel = ruta.relative_to(raiz).as_posix()
                violaciones |= {v for v in frontera._violaciones_test(rel, ruta)
                                if v[0] in ("T1", "T2", "T3")}
        self.assertEqual(
            (len(lineas_t), len(violaciones)), (0, 0),
            "candado 1: %d líneas T en frontera.txt y %d violaciones T1/T2/T3 "
            "en los 7 archivos de launcher" % (len(lineas_t), len(violaciones)))


if __name__ == "__main__":
    unittest.main()
