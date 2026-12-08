import contextlib
import datetime
import io
import json
import os
import re
import sqlite3
import sys
import tempfile
import threading
import types
import unittest
from unittest import mock

import messaging.mailbox as inbox  # noqa: E402
import messaging.launch_queue as launch_queue  # noqa: E402
import messaging.store as store  # noqa: E402

T0 = "2026-10-30 00:40 -0300"
DB_PATH = None  # la base del fixture la lee el adapter falso, no el núcleo


def _db_de_prueba():
    return os.environ.get("OPENCODE_DB") or DB_PATH


class PuertoFalso:
    """Doble del puerto sobre la base del fixture: el núcleo solo ve el contrato."""

    def __init__(self, root):
        self.root = root

    def _connect(self):
        path = _db_de_prueba()
        if not path or not os.path.exists(path):
            return None
        return sqlite3.connect(f"file:{path}?mode=ro", uri=True)

    @staticmethod
    def _comandos(data):
        try:
            contenido = json.loads(data).get("content") or []
        except (ValueError, AttributeError):
            return []
        return [c["state"]["input"]["command"] for c in contenido
                if isinstance(c, dict) and (c.get("state") or {}).get("input")]

    def sesiones(self, root):
        db = self._connect()
        if db is None:
            return []
        out = []
        try:
            cols = {c[1] for c in db.execute("pragma table_info(session_v2)")}
            for fila in db.execute("select * from session_v2"):
                ses = dict(zip([c[1] for c in db.execute("pragma table_info(session_v2)")], fila))
                sid = ses.get("id")
                buzon = None
                for (data,) in db.execute("select data from session_message where session_id=?"
                                          " and type='assistant' order by time_created desc", (sid,)):
                    for cmd in self._comandos(data):
                        m = re.search(r"inbox\.py\s+read\s+\S+\s+([\w.-]+)", cmd)
                        if m:
                            buzon = m.group(1)
                            break
                    if buzon:
                        break
                out.append({"id": sid, "rol": "pm" if ses.get("parent_id") is None else "dev",
                            "buzon": buzon, "ticket": None, "padre": ses.get("parent_id"),
                            "directorio": ses.get("directory"),
                            "titulo": ses.get("title") if "title" in cols else None})
        except sqlite3.Error:
            return []
        finally:
            db.close()
        return out

    def estado(self, sid):
        db = self._connect()
        if db is None:
            return {"estado": "muerta", "desde": ""}
        try:
            cols = {c[1] for c in db.execute("pragma table_info(session_v2)")}
            fila = db.execute("select * from session_v2 where id=?", (sid,)).fetchone()
            if fila is None:
                return {"estado": "muerta", "desde": ""}
            ses = dict(zip([c[1] for c in db.execute("pragma table_info(session_v2)")], fila))
            if "time_busy" in cols and (ses.get("time_busy") or 0) > (ses.get("time_idle") or 0):
                return {"estado": "ocupada", "desde": ""}
            return {"estado": "inactiva", "desde": ""}
        except sqlite3.Error:
            return {"estado": "muerta", "desde": ""}
        finally:
            db.close()

    def ultimo_turno(self, sid):
        db = self._connect()
        if db is None:
            return {}
        try:
            cols = {c[1] for c in db.execute("pragma table_info(session_v2)")}
            fila = db.execute("select directory from session_v2 where id=?", (sid,)).fetchone() \
                if "directory" in cols else None
            usuarios = [r[0] for r in db.execute("select data from session_message"
                                                 " where session_id=? and type='user'"
                                                 " order by time_created", (sid,))]
            asistentes = [r[0] for r in db.execute("select data from session_message"
                                                   " where session_id=? and type='assistant'"
                                                   " order by time_created", (sid,))]
            shell = [cmd for data in asistentes for cmd in self._comandos(data)]
            cuando = db.execute("select max(time_created) from session_message"
                                " where session_id=?", (sid,)).fetchone()[0]
            idle = db.execute("select data from session_message where session_id=?"
                              " and type='idle' order by time_created desc limit 1", (sid,)).fetchone()
            try:
                outcome = json.loads(idle[0]).get("outcome") if idle else None
            except (ValueError, TypeError):
                outcome = None

            def texto(row):
                try:
                    d = json.loads(row)
                    return d.get("text") or "".join(c.get("text", "") for c in d.get("content", [])
                                                    if isinstance(c, dict))
                except (ValueError, AttributeError):
                    return row or ""

            return {"prompt": texto(usuarios[-1]) if usuarios else "",
                    "primer_prompt": texto(usuarios[0]) if usuarios else "",
                    "herramientas": [], "shell": shell, "cuando": cuando,
                    "firmantes": [c for c in shell if "--from" in c],
                    "directorio": fila[0] if fila else "", "outcome": outcome}
        except sqlite3.Error:
            return {}
        finally:
            db.close()


PUERTO_FALSO = types.SimpleNamespace(crear=lambda root: PuertoFalso(root))


def patch_puerto(caso, db=None):
    """El núcleo descubre el adapter falso por datos, igual que en producción."""
    parche = mock.patch.object(launch_queue, "_puertos", return_value=[PUERTO_FALSO])
    parche.start()
    caso.addCleanup(parche.stop)
    if db is not None:
        parche_db = mock.patch.object(sys.modules[__name__], "DB_PATH", db)
        parche_db.start()
        caso.addCleanup(parche_db.stop)


def make_opencode_db(path, sessions):
    """Base sqlite mínima de opencode: sessions es [(sid, root, pm, t, parent)] donde cada
    sesión top-level corrió `inbox.py read <root> <pm>` (misma forma que wake espera)."""
    global DB_PATH
    DB_PATH = path
    db = sqlite3.connect(path)
    db.executescript(
        "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
        " time_busy int, time_idle int);"
        "create table session_message (session_id text, type text, time_created int, data text);")
    for sid, root, pm, t, parent in sessions:
        db.execute("insert into session_v2 values (?,?,?,null,1,2)",
                   (sid, parent, os.path.dirname(root)))
        tool = {"type": "tool", "state": {"input": {"command": f"inbox.py read {root} {pm}"},
                                          "content": [{"type": "text", "text": "ok"}]}}
        db.execute("insert into session_message values (?,'assistant',?,?)",
                   (sid, t, json.dumps({"content": [tool]})))
    db.commit()
    db.close()


def add_read(db_path, sid, cmd_root, pm, t):
    """Otra lectura `inbox.py read <cmd_root> <pm>` de una sesión que ya existe en la base."""
    db = sqlite3.connect(db_path)
    tool = {"type": "tool", "state": {"input": {"command": f"inbox.py read {cmd_root} {pm}"},
                                      "content": [{"type": "text", "text": "ok"}]}}
    db.execute("insert into session_message values (?,?,?,?)",
               (sid, "assistant", t, json.dumps({"content": [tool]})))
    db.commit()
    db.close()


def run(argv, stdin=""):
    out, err, old = io.StringIO(), io.StringIO(), sys.stdin
    sys.stdin = io.StringIO(stdin)
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = inbox.main(argv)
    finally:
        sys.stdin = old
    return code, out.getvalue()


class InboxTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        patch_puerto(self)

    def tearDown(self):
        self.tmp.cleanup()

    def test_send_creates_the_mailbox_and_numbers_messages(self):
        self.assertEqual(inbox.send(self.root, "PM-ui", "PM-ui-2", '[aviso] SIM-26 closed', T0), "M-1")
        self.assertEqual(inbox.send(self.root, "PM-ui", "PO", '[aviso] second', T0), "M-2")
        ms = inbox.messages(self.root, "PM-ui")
        self.assertEqual([(m.id, m.sender, m.text, m.read) for m in ms],
                         [("M-1", "PM-ui-2", "[aviso] SIM-26 closed", "unread"),
                          ("M-2", "PO", "[aviso] second", "unread")])

    # Candado 2026-11-04: archivar saca filas del buzón vivo; el id siguiente no puede repetir
    # uno archivado (M-192 quedó dos veces en PO). PM-ui-2 no cuenta para PM-ui.
    def test_id_no_repite_uno_archivado(self):
        arch = os.path.join(self.root, "archivo")
        os.makedirs(arch)
        for name, mid in (("PM-ui-2026-10.md", 7), ("PM-ui-rescate-2026-11-04.md", 9), ("PM-ui-2-2026-10.md", 50)):
            with open(os.path.join(arch, name), "w", encoding="utf-8") as f:
                f.write(inbox.HEADER.format(pm="x") + inbox.Message(f"M-{mid}", "PO", T0, "x", T0).row() + "\n")
        self.assertEqual(inbox.send(self.root, "PM-ui", "PO", '[aviso] nuevo', T0), "M-10")
        self.assertEqual(inbox.send(self.root, "PM-ui-2", "PO", '[aviso] nuevo', T0), "M-51")

    def test_pipes_and_newlines_survive(self):
        inbox.send(self.root, "PM-ui", "PO", '[aviso] a | b\nc', T0)
        self.assertEqual(inbox.messages(self.root, "PM-ui")[0].text, "[aviso] a \\| b c")
        self.assertIn("a | b c", inbox.read(self.root, "PM-ui"))

    def test_ack_marks_read_and_reports_unknown_ids(self):
        inbox.send(self.root, "PM-ui", "PO", '[aviso] one', T0)
        inbox.send(self.root, "PM-ui", "PO", '[aviso] two', T0)
        self.assertEqual(inbox.ack(self.root, "PM-ui", ["M-1", "M-9"], "2026-10-30 01:00 -0300"),
                         ["M-9"])
        ms = inbox.messages(self.root, "PM-ui")
        self.assertEqual([m.read for m in ms], ["2026-10-30 01:00 -0300", "unread"])
        # Idempotente: repetir el ack (p. ej. tras compactar) no es error ni re-sella la fila.
        self.assertEqual(inbox.ack(self.root, "PM-ui", ["M-1"], "2026-10-30 02:00 -0300"), [])
        self.assertEqual(inbox.messages(self.root, "PM-ui")[0].read, "2026-10-30 01:00 -0300")

    def test_ack_de_un_mensaje_archivado_no_es_error(self):
        os.makedirs(os.path.join(self.root, "archivo"))
        with open(os.path.join(self.root, "archivo", "PM-ui-2026-10.md"), "w", encoding="utf-8") as f:
            f.write(inbox.Message("M-7", "PO", T0, "viejo", "2026-10-30 01:00 -0300").row() + "\n")
        inbox.send(self.root, "PM-ui", "PO", '[aviso] nuevo', T0)
        self.assertEqual(inbox.ack(self.root, "PM-ui", ["M-7", "M-8", "M-99"]), ["M-99"])

    # Candado buzon-propio: cada sesión ve solo su propio buzón. Con no leídos en PM-a y
    # PM-b, pending(root, "PM-a") menciona PM-a y nunca PM-b.
    def test_pending_solo_el_buzon_propio(self):
        self.assertEqual(inbox.pending(self.root, "PM-a"), "")
        inbox.send(self.root, "PM-a", "PO", '[aviso] one', T0)
        inbox.send(self.root, "PM-b", "PO", '[aviso] x', T0)
        out = inbox.pending(self.root, "PM-a")
        self.assertIn("[inbox] PM-a: 1 sin leer (M-1)", out)
        self.assertNotIn("PM-b", out)
        self.assertNotIn("If you are", out)

    def test_pending_sin_identidad_o_buzon_ajeno_no_imprime_nada(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] one', T0)
        self.assertEqual(inbox.pending(self.root, None), "")
        self.assertEqual(inbox.pending(self.root, ""), "")
        self.assertEqual(inbox.pending(self.root, "NoExiste"), "")

    # Los buzones PO y PM-* se resuelven solo por el registro (.pm-sessions.json, siempre
    # activo); estos candados prueban la heurística, que sigue rigiendo para los demás buzones.
    def test_buzon_propio_orden_env_sesion_titulo_nada(self):
        inbox.send(self.root, "rev-a", "PO", '[aviso] one', T0)
        inbox.send(self.root, "rev-b", "PO", '[aviso] x', T0)
        db_path = os.path.join(self.tmp.name, "opencode.db")
        make_opencode_db(db_path, [("ses-A", self.root, "rev-a", 1, None)])
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "rev-b"}):
            # la variable gana al --titulo y a la sesión
            self.assertEqual(inbox.buzon_propio(self.root, "rev-a", sesion="ses-A",
                                                db_path=db_path), "rev-b")
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            # la sesión gana al título
            self.assertEqual(inbox.buzon_propio(self.root, titulo="rev-b", sesion="ses-A",
                                                db_path=db_path), "rev-a")
            self.assertEqual(inbox.buzon_propio(self.root, "rev-a"), "rev-a")
            self.assertIsNone(inbox.buzon_propio(self.root, "dev CAL-1 [x]"))
            self.assertIsNone(inbox.buzon_propio(self.root, None))
            self.assertIsNone(inbox.buzon_propio(self.root, ""))

    # Candado sesión: con dos sesiones top-level (A leyó PM-a, B leyó PM-b), la sesión A
    # recibe solo la línea de PM-a y B solo la de PM-b (cada sesión ve lo que ELLA leyó).
    def test_buzon_por_sesion_aisla_buzones(self):
        inbox.send(self.root, "rev-a", "PO", '[aviso] one', T0)
        inbox.send(self.root, "rev-b", "PO", '[aviso] x', T0)
        db_path = os.path.join(self.tmp.name, "opencode.db")
        make_opencode_db(db_path, [("ses-A", self.root, "rev-a", 1, None),
                                   ("ses-B", self.root, "rev-b", 2, None)])
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            self.assertEqual(inbox.buzon_propio(self.root, sesion="ses-A", db_path=db_path), "rev-a")
            self.assertEqual(inbox.buzon_propio(self.root, sesion="ses-B", db_path=db_path), "rev-b")
            out_a = inbox.pending(self.root, inbox.buzon_propio(self.root, sesion="ses-A",
                                                                  db_path=db_path))
            self.assertIn("rev-a: 1 sin leer", out_a)
            self.assertNotIn("rev-b", out_a)
            out_b = inbox.pending(self.root, inbox.buzon_propio(self.root, sesion="ses-B",
                                                                  db_path=db_path))
            self.assertIn("rev-b: 1 sin leer", out_b)
            self.assertNotIn("rev-a", out_b)
            with mock.patch.dict(os.environ, {"OPENCODE_DB": db_path}):
                code, out = run(["pending", self.root, "--sesion", "ses-A"])
                self.assertEqual(code, 0)
                self.assertIn("rev-a: 1 sin leer", out)
                self.assertNotIn("rev-b", out)

    # Candado: una sesión que leyó PM-a y después PM-b ve PM-b (gana la lectura más reciente).
    def test_ultima_lectura_gana(self):
        # Hermético como sus vecinos: la variable de entorno no participa en este candado.
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            inbox.send(self.root, "rev-a", "PO", '[aviso] one', T0)
            inbox.send(self.root, "rev-b", "PO", '[aviso] x', T0)
            db_path = os.path.join(self.tmp.name, "opencode.db")
            make_opencode_db(db_path, [("ses-A", self.root, "rev-a", 1, None)])
            self.assertEqual(inbox.buzon_propio(self.root, sesion="ses-A", db_path=db_path), "rev-a")
            add_read(db_path, "ses-A", self.root, "rev-b", 2)
            self.assertEqual(inbox.buzon_propio(self.root, sesion="ses-A", db_path=db_path), "rev-b")
            # con comillas también resuelve, y con ruta relativa al directorio de la sesión
            add_read(db_path, "ses-A", '"%s"' % self.root, "rev-a", 3)
            self.assertEqual(inbox.buzon_propio(self.root, sesion="ses-A", db_path=db_path), "rev-a")
            add_read(db_path, "ses-A", "inbox", "rev-b", 4)
            self.assertEqual(inbox.buzon_propio(self.root, sesion="ses-A", db_path=db_path), "rev-b")

    # Candado: una lectura de un buzón de OTRA raíz no cuenta para esta.
    def test_lectura_de_otra_raiz_no_cuenta(self):
        inbox.send(self.root, "rev-a", "PO", '[aviso] one', T0)
        otro = os.path.join(self.tmp.name, "otro")
        os.makedirs(otro)
        inbox.send(otro, "rev-a", "PO", '[aviso] otra', T0)
        db_path = os.path.join(self.tmp.name, "opencode.db")
        make_opencode_db(db_path, [("ses-A", otro, "rev-a", 1, None)])
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            self.assertIsNone(inbox.buzon_propio(self.root, sesion="ses-A", db_path=db_path))
            self.assertEqual(inbox.buzon_propio(otro, sesion="ses-A", db_path=db_path), "rev-a")

    # Candado 2026-11-11: la sesión del PO lee PM-nucleo para revisarlo; si esa fue su
    # última lectura, el aviso mostraba PM-nucleo. Con firmas o destinatario, el candidato
    # tiene que estar entre ellos: PO si lo leyó alguna vez, o nada; nunca PM-a. Sin
    # identidad, sigue ganando la última lectura.
    def test_buzon_propio_respeta_firmas_y_destinatario(self):
        inbox.send(self.root, "rev-po", "X", '[aviso] one', T0)
        inbox.send(self.root, "rev-a", "X", '[aviso] x', T0)
        inbox.send(self.root, "rev-b", "X", '[aviso] y', T0)
        db_path = os.path.join(self.tmp.name, "opencode.db")
        global DB_PATH
        DB_PATH = db_path
        db = sqlite3.connect(db_path)
        db.executescript(
            "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
            " time_busy int, time_idle int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        db.execute("insert into session_v2 values ('ses-rev-po',null,?,null,1,2)",
                   (os.path.dirname(self.root),))
        db.execute("insert into session_message values ('ses-rev-po','user',0,?)",
                   (json.dumps({"text": "TO: rev-po"}),))
        db.execute("insert into session_v2 values ('ses-PM',null,?,null,1,2)",
                   (os.path.dirname(self.root),))
        db.commit()
        db.close()
        add_read(db_path, "ses-rev-po", self.root, "rev-po", 1)
        add_read(db_path, "ses-rev-po", self.root, "rev-a", 2)  # última lectura: revisión ajena
        db = sqlite3.connect(db_path)
        firma = {"type": "tool", "state": {"input": {"command": "inbox.py send --to rev-a --from rev-po 'rev'"}}}
        db.execute("insert into session_message values ('ses-rev-po','assistant',3,?)",
                   (json.dumps({"content": [firma]}),))
        db.commit()
        db.close()
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            # firmada rev-po y con destinatario rev-po: salta rev-a y muestra rev-po
            self.assertEqual(inbox.buzon_propio(self.root, sesion="ses-rev-po", db_path=db_path), "rev-po")
            # ni el título la devuelve a rev-a: la identidad manda
            self.assertEqual(inbox.buzon_propio(self.root, titulo="rev-a", sesion="ses-rev-po",
                                                db_path=db_path), "rev-po")
            # solo destinatario (sin --from) vale igual
            add_read(db_path, "ses-PM", self.root, "rev-a", 1)
            add_read(db_path, "ses-PM", self.root, "rev-b", 2)
            db = sqlite3.connect(db_path)
            db.execute("insert into session_message values ('ses-PM','user',0,?)",
                       (json.dumps({"text": "TO: rev-a"}),))
            db.commit()
            db.close()
            self.assertEqual(inbox.buzon_propio(self.root, sesion="ses-PM", db_path=db_path), "rev-a")
        # firmada rev-po sin haber leído rev-po nunca: nada, nunca rev-a
        db_path2 = os.path.join(self.tmp.name, "opencode2.db")
        DB_PATH = db_path2
        db = sqlite3.connect(db_path2)
        db.executescript(
            "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
            " time_busy int, time_idle int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        db.execute("insert into session_v2 values ('ses-PO2',null,?,null,1,2)",
                   (os.path.dirname(self.root),))
        db.commit()
        db.close()
        add_read(db_path2, "ses-PO2", self.root, "rev-a", 1)
        db = sqlite3.connect(db_path2)
        db.execute("insert into session_message values ('ses-PO2','assistant',2,?)",
                   (json.dumps({"content": [firma]}),))
        db.commit()
        db.close()
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            self.assertIsNone(inbox.buzon_propio(self.root, sesion="ses-PO2", db_path=db_path2))
            # con identidad conocida el título no vale como respaldo: nada, nunca rev-a
            self.assertIsNone(inbox.buzon_propio(self.root, titulo="rev-a", sesion="ses-PO2",
                                                 db_path=db_path2))

    # Candado de superficie: inbox.py no depende del modulo wake (sin importarlo ni usar
    # su heuristica find_session); los datos de `.wakes.log` se leen directo del archivo
    # (EJEC-DP: el diagnostico cuenta wakes por buzon sin pasar por wake.py).
    def test_inbox_no_importa_wake(self):
        with open(os.path.abspath(inbox.__file__), encoding="utf-8") as f:
            src = f.read()
        self.assertNotRegex(src, r"(?m)^\s*(import|from)\s+wake\b")
        self.assertNotRegex(src, r"find_session")
        # ESTRUCTURA-CORTE-INBOX: la lectura directa de `.wakes.log` vive en mailbox.py.
        self.assertIn(".wakes.log", src)

    def test_sin_db_sin_env_sin_titulo_vacio_y_exit_0(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] one', T0)
        missing = os.path.join(self.tmp.name, "no-existe.db")
        with mock.patch.dict(os.environ, {"OPENCODE_DB": missing}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            self.assertIsNone(inbox.buzon_propio(self.root))
            self.assertIsNone(inbox.buzon_propio(self.root, titulo="NoExiste", sesion="ses-X"))
            self.assertEqual(inbox.pending(self.root, inbox.buzon_propio(self.root)), "")
            self.assertEqual(run(["pending", self.root]), (0, ""))
            # sin base la sesión se salta y el título válido sigue valiendo
            self.assertEqual(inbox.buzon_propio(self.root, titulo="PM-a"), "PM-a")
            code, out = run(["pending", self.root, "--titulo", "PM-a"])
            self.assertEqual(code, 0)
            self.assertIn("PM-a: 1 sin leer", out)
        # base corrupta: cae a título y luego a nada, nunca rompe el turno
        roto = os.path.join(self.tmp.name, "roto.db")
        with open(roto, "w", encoding="utf-8") as f:
            f.write("esto no es sqlite")
        with mock.patch.dict(os.environ, {"OPENCODE_DB": roto}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            self.assertIsNone(inbox.buzon_propio(self.root, sesion="ses-X"))
            self.assertEqual(run(["pending", self.root, "--sesion", "ses-X"]), (0, ""))

    def test_check_flags_old_unread_only(self):
        inbox.send(self.root, "PM-ui", "PO", '[aviso] old', T0)
        inbox.send(self.root, "PM-ui", "PO", '[aviso] read', T0)
        inbox.ack(self.root, "PM-ui", ["M-2"])
        later = datetime.datetime.strptime("2026-10-30 06:40 -0300", inbox.FMT)
        flags = inbox.check(self.root, 4, later)
        self.assertEqual(flags, ["PM-ui: M-1 from PO unread for 6 h"])
        self.assertEqual(inbox.check(self.root, 8, later), [])

    def test_bad_names_are_refused(self):
        with self.assertRaises(ValueError):
            inbox.send(self.root, "../etc", "PO", '[aviso] x')
        self.assertEqual(run(["send", self.root, "--to", "PM ui", "--from", "PO", '[aviso] x'])[0], 2)

    # Candado DREAM-F8: --msg es alias del texto posicional (los prompts DREAM lo usan);
    # error si vienen ambos o ninguno. El posicional sigue funcionando (no-regresión).
    def test_send_msg_es_alias_del_texto(self):
        self.assertEqual(run(["send", self.root, "--to", "PM-a", "--from", "PO",
                              "--msg", '[aviso] hola alias']), (0, "M-1\n"))
        self.assertEqual([m.text for m in inbox.messages(self.root, "PM-a")], ["[aviso] hola alias"])

    def test_send_msg_y_texto_ambos_o_ninguno_falla(self):
        self.assertEqual(run(["send", self.root, "--to", "PM-a", "--from", "PO",
                              "--msg", "x", '[aviso] y'])[0], 2)
        self.assertEqual(run(["send", self.root, "--to", "PM-a", "--from", '[aviso] PO'])[0], 2)
        self.assertEqual(inbox.messages(self.root, "PM-a"), [])

    def test_send_dev_exige_sesion_viva_del_buzon_real(self):
        qdir = os.path.join(self.root, ".lanzar")
        os.makedirs(qdir)
        db_path = os.path.join(self.tmp.name, "opencode.db")
        make_opencode_db(db_path, [("ses-dev", self.root, "dev-real", 1, None)])
        pedido = dict(id="T-1--PM-a--1", ticket="T-1", session="ses-dev")
        inbox.write_request(os.path.join(qdir, "log"), pedido)
        with contextlib.closing(sqlite3.connect(db_path)) as db, db:
            db.execute("insert into session_message values (?, 'user', 0, ?)",
                       ("ses-dev", json.dumps({"text": "TO: dev-real\n\nEncargo"})))

        def enviar(buzon):
            return inbox.main(["send", self.root, "--to", buzon, "--from", "PM-a", "[aviso] encargo"])

        def rechazar(buzon):
            err = io.StringIO()
            with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(enviar(buzon), 2)
            self.assertIn("dev terminado: usa inbox.py lanzar", err.getvalue())
            self.assertFalse(os.path.exists(inbox.path_of(self.root, buzon)))

        with mock.patch.dict(os.environ, {"OPENCODE_DB": db_path}):
            rechazar("dev-real")  # sesión idle
            with contextlib.closing(sqlite3.connect(db_path)) as db, db:
                db.execute("update session_v2 set time_busy = 3")
            rechazar("dev-T-1")  # el ticket no es el buzón del prompt
            rechazar("dev-real-otro")
            recibo = os.path.join(qdir, pedido["id"] + ".delivery")
            for estado in ("superseded", "finished", "closed", "descartado", "verified"):
                with self.subTest(estado=estado):
                    inbox.write_request(recibo, dict(pedido, status=estado))
                    rechazar("dev-real")
            os.remove(recibo)
            procesados = os.path.join(qdir, ".aviso-dev")
            with open(procesados, "w", encoding="utf-8") as f:
                f.write("ses-dev\n")
            rechazar("dev-real")
            os.remove(procesados)
            inbox.write_request(recibo, dict(pedido, status="delivered"))
            with contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(enviar("dev-real"), 0)
            self.assertEqual(out.getvalue(), "M-1\n")
            self.assertEqual([m.text for m in inbox.messages(self.root, "dev-real")], ["[aviso] encargo"])

    def test_send_dev_con_to_generico_o_ausente_usa_ticket_del_pedido(self):
        qdir = os.path.join(self.root, ".lanzar")
        os.makedirs(qdir)
        db_path = os.path.join(self.tmp.name, "opencode.db")
        casos = [
            ("MERGE-SIN-CEREMONIA", "TO: dev MERGE-SIN-CEREMONIA-P6R2 (reintento)"),
            ("QTEST-6-P7-R4", "TO: dev QTEST-6-P7-R4R2 (reintento)"),
            ("T-2", "Encargo sin encabezado"),
        ]
        make_opencode_db(db_path, [(ticket, self.root, f"dev-{ticket}", 1, None)
                                  for ticket, _ in casos])
        with contextlib.closing(sqlite3.connect(db_path)) as db, db:
            db.execute("update session_v2 set time_busy = 3")
            db.executemany("insert into session_message values (?, 'user', 0, ?)",
                           [(ticket, json.dumps({"text": prompt})) for ticket, prompt in casos])
        with open(os.path.join(qdir, "log"), "w", encoding="utf-8") as f:
            for ticket, _ in casos:
                f.write(json.dumps(dict(id=f"{ticket}--PM-a--1", ticket=ticket, session=ticket)) + "\n")
        with mock.patch.dict(os.environ, {"OPENCODE_DB": db_path}):
            for ticket, _ in casos:
                with self.subTest(ticket=ticket):
                    buzon = f"dev-{ticket}"
                    self.assertEqual(run(["send", self.root, "--to", buzon, "--from", "PM-a", '[aviso] encargo']),
                                     (0, "M-1\n"))
                    self.assertEqual([m.text for m in inbox.messages(self.root, buzon)], ["[aviso] encargo"])

    def test_send_sin_lanzamiento_solo_rechaza_dev(self):
        for buzon in ("PM-a", "PO", "claude", "codex"):
            with self.subTest(buzon=buzon):
                # UN-MENSAJE-POR-HECHO: al buzón con rol po, un PM debe pedir algo.
                texto = "[bloqueo] aviso" if buzon == "PO" else "[aviso] aviso"
                self.assertEqual(run(["send", self.root, "--to", buzon, "--from", "PM-a", texto]),
                                 (0, "M-1\n"))
        with mock.patch.dict(os.environ, {"OPENCODE_DB": os.path.join(self.tmp.name, "sin.db")}):
            self.assertEqual(run(["send", self.root, "--to", "dev-a", "--from", "PM-a", '[aviso] aviso']),
                             (2, ""))
        self.assertFalse(os.path.exists(inbox.path_of(self.root, "dev-a")))
        self.assertEqual(inbox.send(self.root, "PM-a", "lanzador", '[aviso] terminó',
                                    clase="resultado"), "M-2")

    def test_concurrent_sends_keep_every_message(self):
        threads = [threading.Thread(target=inbox.send, args=(self.root, "PM-ui", f"PM-{i}", "[aviso] x"))
                   for i in range(20)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        ids = [m.id for m in inbox.messages(self.root, "PM-ui")]
        self.assertEqual(sorted(ids, key=lambda i: int(i[2:])), [f"M-{i}" for i in range(1, 21)])

    def test_hook_devuelve_texto_sin_prefijo_json(self):
        inbox.send(self.root, "PM-a", "PO", "[aviso] hay un mensaje nuevo")
        inbox.send(self.root, "PM-b", "PO", "[aviso] mensaje ajeno")
        evento = json.dumps({"hook_event_name": "UserPromptSubmit", "turn_id": "turno-1"})
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-a"}):
            code, out = run(["hook", self.root], evento)
            self.assertEqual(code, 0)
            self.assertEqual(out, "Buzón " + inbox.pending(self.root, "PM-a").removeprefix("[inbox] ") + "\n")
            inbox.ack(self.root, "PM-a", ["M-1"])
            self.assertEqual(run(["hook", self.root], evento), (0, ""))

    def test_cli_round_trip_and_hook(self):
        self.assertEqual(run(["send", self.root, "--to", "PM-a", "--from", "PO", '[aviso] hi']),
                         (0, "M-1\n"))
        self.assertEqual(run(["send", self.root, "--to", "PM-b", "--from", "PO", '[aviso] hey']),
                         (0, "M-1\n"))
        # sin identidad el hook no imprime nada, pero no falla
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            code, out = run(["hook", self.root], json.dumps({"hook_event_name": "UserPromptSubmit"}))
            self.assertEqual(code, 0)
            self.assertEqual(out, "")
        # con identidad imprime solo su buzón
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-a"}):
            code, out = run(["hook", self.root], json.dumps({"hook_event_name": "UserPromptSubmit"}))
            self.assertEqual(code, 0)
            self.assertIn("PM-a: 1 sin leer", out)
            self.assertNotIn("PM-b", out)
        self.assertEqual(run(["hook", self.root], "not json")[0], 0)
        # el hook nunca falla, aunque la raíz no exista
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            self.assertEqual(run(["hook", os.path.join(self.tmp.name, "no-existe")])[0], 0)
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-a"}):
            self.assertEqual(run(["ack", self.root, "PM-a", "M-1"]), (0, "ok\n"))
            self.assertEqual(run(["pending", self.root]), (0, ""))
            # la variable gana al --titulo: aunque pida PM-b, avisa PM-a
            inbox.send(self.root, "PM-a", "PO", '[aviso] otro')
            code, out = run(["pending", self.root, "--titulo", "PM-b"])
            self.assertEqual(code, 0)
            self.assertIn("PM-a: 1 sin leer", out)
            self.assertNotIn("PM-b", out)
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("AGENT_RELAY_BUZON", None)
            code, out = run(["pending", self.root, "--titulo", "PM-b"])
            self.assertEqual(code, 0)
            self.assertIn("[inbox] PM-b: 1 sin leer (M-1)", out)
            self.assertIn("Léelos antes que nada: inbox.py read " + self.root + " PM-b", out)
            # --buzon sigue valiendo como alias de --titulo
            code, out = run(["pending", self.root, "--buzon", "PM-b"])
            self.assertEqual(code, 0)
            self.assertIn("[inbox] PM-b: 1 sin leer (M-1)", out)
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-a"}):
            self.assertEqual(run(["ack", self.root, "PM-a", "M-1"]), (0, "ok\n"))  # repetir el ack no falla
            self.assertEqual(run(["ack", self.root, "PM-a", "M-9"])[0], 2)  # un id que nunca existió sí
        # EJEC-DP: check muestra el drenaje y cierra con ok si no hay flags.
        with mock.patch.object(inbox, "diagnostico", return_value=([], [])):
            code, out = run(["check", self.root])
        self.assertEqual(code, 0)
        self.assertTrue(out.endswith("ok\n"))

    def test_inbox_js_pasa_titulo_y_sesion_a_pending(self):
        # Candado de superficie: si inbox.js vuelve a llamar pending sin el título o sin el
        # sessionID, la sesión pierde su identidad y el aviso general sobra; este test lo delata.
        js = os.path.join(os.path.dirname(__file__), "..", "..", "..", "..", "adapters", "opencode", "inbox.js")
        with open(os.path.abspath(js), encoding="utf-8") as f:
            src = f.read()
        self.assertIn("--titulo", src)
        self.assertIn("--sesion", src)
        self.assertRegex(src, r"pending\(session\?\.title,\s*req\.sessionID\)")
        self.assertNotRegex(src, r"pending\(\s*\)")

    def test_aviso_con_imperativo_advierte_CAL28(self):
        # CAL-28: [aviso] con imperativo en primeras palabras advierte en stderr y no bloquea
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            mid = inbox.send(self.root, "PM-ui", "PO", "[aviso] avanza tus pending")
        self.assertEqual(mid, "M-1")
        self.assertIn("advertencia", err.getvalue().lower())
        self.assertIn("avanza", err.getvalue().lower())
        self.assertIn("[encargo]", err.getvalue())
        # el mensaje se envía igual
        self.assertEqual(inbox.messages(self.root, "PM-ui")[0].text, "[aviso] avanza tus pending")
        # prueba de que falla: si se quita el aviso check, err sería vacío
        self.assertTrue(err.getvalue() != "", "CAL-28: [aviso] con 'avanza' debe advertir")
        # otros imperativos también advierten
        for verb in inbox.AVISO_IMPERATIVOS:
            tmp = tempfile.TemporaryDirectory()
            root2 = os.path.join(tmp.name, "inbox")
            eout, eerr = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(eout), contextlib.redirect_stderr(eerr):
                inbox.send(root2, "PM-ui", "PO", f"[aviso] {verb} algo")
            self.assertIn(verb, eerr.getvalue().lower(), f"debe advertir con '{verb}'")
            tmp.cleanup()
        # [aviso] sin imperativo no advierte
        eout, eerr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(eout), contextlib.redirect_stderr(eerr):
            inbox.send(self.root, "PM-ui", "PO", "[aviso] SIM-26 cerrado en 53577e73")
        self.assertEqual(eerr.getvalue(), "")
        # [encargo] con verbo no advierte (no es aviso)
        eout, eerr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(eout), contextlib.redirect_stderr(eerr):
            inbox.send(self.root, "PM-ui", "PO", "[encargo] avanza tus pending")
        self.assertEqual(eerr.getvalue(), "")
        # lista en un solo lugar
        self.assertEqual(set(inbox.AVISO_IMPERATIVOS), {"haz", "avanza", "pide", "corrige", "lanza", "revisa", "cierra"})

def _propio(test):
    fn = getattr(inbox, 'ack_propio', None)
    if fn is None:
        test.fail('sin ack_propio en inbox: sin fix de identidad')
    return fn


class AckIdentidadTest(unittest.TestCase):
    """M-1838: el ack solo lo hace el dueño del buzón y deja huella del actor."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        patch_puerto(self)
        env = mock.patch.dict(os.environ, {}, clear=False)
        env.start()
        self.addCleanup(env.stop)
        os.environ.pop("AGENT_RELAY_BUZON", None)

    def _ack_cli(self, argv):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            code = inbox.main(argv)
        return code, err.getvalue()

    def test_ack_ajeno_falla_y_deja_el_mensaje_no_leido(self):
        inbox.send(self.root, "claude", "PM-urgencias", '[aviso] firma #726', T0)
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "codex"}):
            code, err = self._ack_cli(["ack", self.root, "claude", "M-1"])
        self.assertEqual(code, 2)
        self.assertIn("ack del buzón claude rechazado para el actor codex", err)
        self.assertTrue(inbox.messages(self.root, "claude")[0].unread)

    def test_ack_sin_identidad_nombra_al_actor_y_no_marca(self):
        inbox.send(self.root, "claude", "PM-urgencias", '[aviso] firma #727', T0)
        code, err = self._ack_cli(["ack", self.root, "claude", "M-1"])
        self.assertEqual(code, 2)
        self.assertIn("ack del buzón claude rechazado para el actor sin identidad", err)
        self.assertTrue(inbox.messages(self.root, "claude")[0].unread)

    def test_ack_propio_deja_huella_y_distingue_al_actor(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] uno', T0)
        inbox.send(self.root, "PM-b", "PO", '[aviso] dos', T0)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-a": {"harness": "opencode", "id": "ses_A"}}, f)
        self.assertEqual(_propio(self)(self.root, "PM-a", ["M-1"], "2026-10-30 01:00 -0300",
                                       sesion="ses_A"), [])
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-b"}):
            self.assertEqual(_propio(self)(self.root, "PM-b", ["M-1"]), [])
        a, b = (inbox.messages(self.root, x)[0] for x in ("PM-a", "PM-b"))
        self.assertIn(f"buzon=PM-a pid={os.getpid()} ses=ses_A harness=opencode", a.ack_by)
        self.assertIn(f"buzon=PM-b pid={os.getpid()} ses=- harness=-", b.ack_by)
        self.assertNotEqual(a.ack_by, b.ack_by)
        self.assertFalse(a.unread)
        self.assertFalse(b.unread)

    def test_cli_con_sesion_registrada_acepta_y_sella(self):
        inbox.send(self.root, "claude", "PM-urgencias", '[aviso] firma #728', T0)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"claude": {"harness": "claude", "id": "ses_claude"}}, f)
        err = io.StringIO()
        try:
            with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()) as out:
                code = inbox.main(["ack", self.root, "claude", "M-1", "--sesion", "ses_claude"])
        except SystemExit as exc:
            self.fail(f"sin --sesion en la CLI de ack: sin fix de identidad ({exc})")
        self.assertEqual((code, out.getvalue(), err.getvalue()), (0, "ok\n", ""))
        self.assertIn("ses=ses_claude harness=claude", inbox.messages(self.root, "claude")[0].ack_by)

    def test_sesion_registrada_gana_a_un_env_filtrado_del_servicio(self):
        """M-6781: el servicio heredó AGENT_RELAY_BUZON=PM-ejecutable."""
        inbox.send(self.root, "PM-urgencias", "PO", '[aviso] tres', T0)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-urgencias": {"harness": "opencode", "id": "ses_U"}}, f)
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-ejecutable"}):
            code, err = self._ack_cli(["ack", self.root, "PM-urgencias", "M-1",
                                       "--sesion", "ses_U"])
        self.assertEqual((code, err), (0, ""))
        self.assertFalse(inbox.messages(self.root, "PM-urgencias")[0].unread)

    def test_huella_nombra_la_sesion_del_actor_no_la_del_buzon(self):
        inbox.send(self.root, "claude", "PM-urgencias", '[aviso] firma #729', T0)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"claude": {"harness": "claude", "id": "ses_PO"}}, f)
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "claude"}):
            self.assertEqual(_propio(self)(self.root, "claude", ["M-1"],
                                           sesion="ses_dev_R2"), [])
        fila = inbox.messages(self.root, "claude")[0].ack_by
        self.assertIn("ses=ses_dev_R2", fila)
        self.assertNotIn("ses=ses_PO", fila)

    def test_filas_viejas_y_nuevas_sobreviven_a_read_y_archivar(self):
        import board.archive as archivar
        vieja = inbox.Message("M-1", "PO", T0, '[aviso] vieja', "2026-10-30 01:00 -0300").row()
        try:
            nueva = inbox.Message("M-2", "PO", T0, '[aviso] nueva', "2026-10-30 01:00 -0300",
                                  "buzon=PM-a pid=1 ses=ses_A harness=opencode").row()
        except TypeError:
            self.fail("sin huella en inbox.Message: sin fix de identidad")
        with open(os.path.join(self.root, "PM-a.md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-a") + vieja + "\n" + nueva + "\n")
        inbox.send(self.root, "PM-a", "PO", '[aviso] tope', T0)  # M-3: no se archiva
        ms = inbox.messages(self.root, "PM-a")
        self.assertEqual([(m.id, m.ack_by) for m in ms],
                         [("M-1", ""), ("M-2", "buzon=PM-a pid=1 ses=ses_A harness=opencode"),
                          ("M-3", "")])
        self.assertIn("[aviso] vieja", inbox.read(self.root, "PM-a", todos=True))
        self.assertIn("[aviso] nueva", inbox.read(self.root, "PM-a", todos=True))
        ahora = datetime.datetime.strptime("2026-11-30 01:00 -0300", inbox.FMT)
        self.assertEqual(archivar.mailboxes(self.root, ahora, False),
                         ["PM-a: 2 filas leídas a inbox/archivo/"])
        with open(os.path.join(self.root, "archivo", "PM-a-2026-10.md"), encoding="utf-8") as f:
            archivadas = f.read()
        self.assertIn(vieja, archivadas)
        self.assertIn(nueva, archivadas)
        self.assertEqual([m.id for m in inbox.messages(self.root, "PM-a")], ["M-3"])


class RelevadaTest(unittest.TestCase):
    """SESION-RELEVADA (2026-11-20): `inbox.py relevada` dice si una sesión PM/PO
    fue reemplazada. La registrada pasa, la vieja se marca con la vigente, el
    resto es ajeno y pasa."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        patch_puerto(self)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-ejecutable": {"harness": "opencode", "id": "ses_NEW"}}, f)
        with open(os.path.join(self.root, "PM-ejecutable.md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-ejecutable"))
        self.db = os.path.join(self.tmp.name, "opencode.db")
        global DB_PATH
        DB_PATH = self.db
        db = sqlite3.connect(self.db)
        db.executescript(
            "create table session_v2 (id text primary key, parent_id text, directory text,"
            " time_archived int, title text);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        db.execute("insert into session_v2 values ('ses_NEW',null,?,null,'PM-ejecutable')",
                   (os.path.dirname(self.root),))
        db.execute("insert into session_v2 values ('ses_OLD',null,?,null,'PM-ejecutable (relevo)')",
                   (os.path.dirname(self.root),))
        tool = {"type": "tool", "state": {"input": {"command": f"inbox.py read {self.root} PM-ejecutable"}},
                "content": [{"type": "text", "text": "ok"}]}
        db.execute("insert into session_message values ('ses_OLD','assistant',1,?)",
                   (json.dumps({"content": [tool]}),))
        db.commit()
        db.close()
        env = mock.patch.dict(os.environ, {}, clear=False)
        env.start()
        self.addCleanup(env.stop)
        os.environ.pop("AGENT_RELAY_BUZON", None)

    def test_registrada_vigente_vieja_relevada_y_resto_ajeno(self):
        self.assertEqual(inbox.relevo_estado(self.root, "ses_NEW", self.db),
                         ("vigente", "PM-ejecutable", "ses_NEW"))
        # por título: la vieja ni siquiera necesita haber leído
        db = sqlite3.connect(self.db)
        db.execute("delete from session_message where session_id='ses_OLD'")
        db.commit()
        db.close()
        self.assertEqual(inbox.relevo_estado(self.root, "ses_OLD", self.db),
                         ("relevada", "PM-ejecutable", "ses_NEW"))
        self.assertEqual(inbox.relevo_estado(self.root, "ses_OTRA", self.db),
                         ("ajena", None, None))
        self.assertEqual(inbox.relevo_estado(self.root, "", self.db), ("ajena", None, None))

    def test_vieja_sin_titulo_relevada_por_lectura(self):
        db = sqlite3.connect(self.db)
        db.execute("update session_v2 set title='otra cosa' where id='ses_OLD'")
        db.commit()
        db.close()
        self.assertEqual(inbox.relevo_estado(self.root, "ses_OLD", self.db),
                         ("relevada", "PM-ejecutable", "ses_NEW"))

    def test_buzon_reclama_por_variable_aunque_no_haya_rastro_en_base(self):
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-ejecutable"}):
            self.assertEqual(inbox.relevo_estado(self.root, "ses_NUEVA_SIN_RASTRO", self.db),
                             ("relevada", "PM-ejecutable", "ses_NEW"))
            self.assertEqual(inbox.relevo_estado(self.root, "ses_NEW", self.db),
                             ("vigente", "PM-ejecutable", "ses_NEW"))

    def test_sin_registro_pasa(self):
        os.remove(os.path.join(self.root, ".pm-sessions.json"))
        self.assertEqual(inbox.relevo_estado(self.root, "ses_OLD", self.db),
                         ("ajena", None, None))

    def test_cli_redonda(self):
        code, out = run(["relevada", self.root, "--sesion", "ses_OLD", "--db", self.db])
        self.assertEqual((code, out.strip()), (0, "relevada PM-ejecutable ses_NEW"))
        code, out = run(["relevada", self.root, "--sesion", "ses_NEW", "--db", self.db])
        self.assertEqual((code, out.strip()), (0, "vigente PM-ejecutable"))
        code, out = run(["relevada", self.root, "--sesion", "ses_OTRA", "--db", self.db])
        self.assertEqual((code, out.strip()), (0, "ajena"))


class IdMonotonoTest(unittest.TestCase):
    """INBOX-ID-MONOTONO: contador por buzón bajo el flock; el parse ya no decide el id."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        patch_puerto(self)

    def _archivo(self, pm, filas):
        with open(os.path.join(self.root, pm + ".md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm=pm) + "".join(r + "\n" for r in filas))

    def test_contador_manda_sobre_parse_con_huella(self):
        filas = [inbox.Message(f"M-{i}", "PO", T0, "[aviso] x", "unread",
                               f"buzon=PM-ui pid={i}").row() for i in range(1, 6)]
        filas += [inbox.Message(f"M-{i}", "PO", T0, "[aviso] x", "unread").row() for i in (6, 7)]
        self._archivo("PM-ui", filas)
        self.assertEqual(len(inbox.parse("".join(f + "\n" for f in filas))), 7)
        self.assertEqual(inbox.send(self.root, "PM-ui", "PO", "[aviso] nuevo", T0), "M-8")
        # rojo-sin-fix legítimo: en la base no existe .seq (FileNotFoundError sería
        # error, no fallo); la ausencia se afirma para que en base falle, no errore.
        self.assertTrue(os.path.exists(os.path.join(self.root, "PM-ui.md.seq")),
                        "sin .seq no hay contador que mande sobre el parse")
        with open(os.path.join(self.root, "PM-ui.md.seq"), encoding="utf-8") as f:
            self.assertEqual(f.read(), "8")
        # una fila repetida y atrasada no baja el contador: .seq manda sobre el duplicado
        with open(os.path.join(self.root, "PM-ui.md"), "a", encoding="utf-8") as f:
            f.write(inbox.Message("M-5", "PO", T0, "[aviso] viejo", "unread").row() + "\n")
        self.assertEqual(inbox.send(self.root, "PM-ui", "PO", "[aviso] otro", T0), "M-9")

    def test_send_concurrente_no_repite_id(self):
        barrera = threading.Barrier(2)
        ids = []

        def enviar(i):
            barrera.wait()
            ids.append(inbox.send(self.root, "PM-ui", f"PM-{i}", "[aviso] x", T0))

        hilos = [threading.Thread(target=enviar, args=(i,)) for i in range(2)]
        for h in hilos:
            h.start()
        for h in hilos:
            h.join()
        self.assertEqual(sorted(ids), ["M-1", "M-2"])
        self.assertEqual(sorted(m.id for m in inbox.messages(self.root, "PM-ui")), ["M-1", "M-2"])
        self.assertTrue(os.path.exists(os.path.join(self.root, "PM-ui.md.seq")),
                        "sin .seq no hay contador concurrente que afirmar")
        with open(os.path.join(self.root, "PM-ui.md.seq"), encoding="utf-8") as f:
            self.assertEqual(f.read(), "2")

    def test_ack_fila_con_huella_no_revienta_en_ningun_parse(self):
        huella = "buzon=PM-ui pid=1 ses=ses_A harness=opencode"
        self._archivo("PM-ui", [inbox.Message("M-1", "PO", T0, "[aviso] x", "unread", huella).row()])
        self.assertEqual(inbox.ack(self.root, "PM-ui", ["M-1"], T0, actor=huella), [])
        marcada = inbox.messages(self.root, "PM-ui")[0]
        self.assertFalse(marcada.unread)
        self.assertEqual(marcada.ack_by, huella)
        # copia vieja: ROW casa pero el parse de 4 celdas rechaza la fila con huella
        self._archivo("PM-ui", [
            inbox.Message("M-2", "PO", T0, "[aviso] plana", "unread").row(),
            inbox.Message("M-3", "PO", T0, "[aviso] con huella", "unread", huella).row()])

        def parse_viejo(texto):
            encontrados = []
            for linea in texto.splitlines():
                m = inbox.ROW.match(linea)
                if m:
                    celdas = [c.strip() for c in inbox.CELL.split(m.group(2))]
                    if len(celdas) == 4:
                        encontrados.append(inbox.Message(m.group(1), *celdas))
            return encontrados

        err = io.StringIO()
        with mock.patch.object(store, "parse", parse_viejo), contextlib.redirect_stderr(err):
            try:
                resultado = inbox.ack(self.root, "PM-ui", ["M-2", "M-3"], T0, actor=huella)
            except IndexError:
                self.fail("ack revienta con fila no parseada (IndexError): debe saltarla con aviso")
            self.assertEqual(resultado, ["M-3"])
        ms = {m.id: m for m in inbox.messages(self.root, "PM-ui")}
        self.assertFalse(ms["M-2"].unread)
        self.assertTrue(ms["M-3"].unread)

    def test_backfill_archivado_manda(self):
        os.makedirs(os.path.join(self.root, "archivo"))
        with open(os.path.join(self.root, "archivo", "PM-ui-2026-10.md"), "w", encoding="utf-8") as f:
            f.write(inbox.Message("M-50", "PO", T0, "[aviso] archivado", T0).row() + "\n")
        self._archivo("PM-ui", [inbox.Message("M-10", "PO", T0, "[aviso] vivo", "unread").row()])
        self.assertEqual(inbox.send(self.root, "PM-ui", "PO", "[aviso] nuevo", T0), "M-51")

    def test_ack_marca_todas_las_filas_de_un_id_duplicado(self):
        huella = "buzon=claude pid=1 ses=ses_A harness=opencode"
        self._archivo("claude", [
            inbox.Message("M-5258", "mergear", T0, "[bloqueo] primero", "unread", huella).row(),
            inbox.Message("M-5258", "PM-urgencias", T0, "[encargo] repetido", "unread", huella).row(),
            inbox.Message("M-5259", "PM-calidad-tests", T0, "[bloqueo] segundo", "unread", huella).row(),
            inbox.Message("M-5259", "PM-urgencias", T0, "[encargo] repetido", "unread", huella).row()])
        self.assertEqual(inbox.ack(self.root, "claude", ["M-5258", "M-5259"], T0, actor=huella), [])
        ms = inbox.messages(self.root, "claude")
        self.assertEqual([m.id for m in ms], ["M-5258", "M-5258", "M-5259", "M-5259"])
        self.assertEqual([m.unread for m in ms], [False, False, False, False])
        self.assertTrue(all(m.ack_by == huella for m in ms))

    def test_seq_atrasado_sobre_vivo_con_huella_da_max_mas_uno(self):
        huella = "buzon=PM-ui pid=1 ses=ses_A harness=opencode"
        filas = [inbox.Message(f"M-{i}", "PO", T0, "[aviso] x", "unread", huella).row()
                 for i in (1, 2, 3)]
        self._archivo("PM-ui", filas)
        # un proceso con la skill vieja escribió M-3 sin subir .seq: quedó en 1
        with open(os.path.join(self.root, "PM-ui.md.seq"), "w", encoding="utf-8") as f:
            f.write("1")
        self.assertEqual(inbox.send(self.root, "PM-ui", "PO", "[aviso] nuevo", T0), "M-4")
        self.assertEqual([m.id for m in inbox.messages(self.root, "PM-ui")],
                         ["M-1", "M-2", "M-3", "M-4"])
        with open(os.path.join(self.root, "PM-ui.md.seq"), encoding="utf-8") as f:
            self.assertEqual(f.read(), "4")


class ObligacionAbiertaTest(unittest.TestCase):
    """OBLIGACION-ABIERTA: qué exige `_decisiones_pendientes` y qué la cierra."""

    CORTE = "2026-11-29 00:00 -0300"
    TARDE = "2026-11-29 09:00 -0300"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w", encoding="utf-8") as f:
            json.dump({"corte_arranque": self.CORTE}, f)

    def tearDown(self):
        self.tmp.cleanup()

    def pares(self):
        corte = datetime.datetime.strptime(self.CORTE, inbox.FMT)
        return [(pm, m.id) for pm, m in inbox._decisiones_pendientes(self.root, corte)]

    def test_encargo_con_pregunta_de_claude_exige_y_el_ack_no_la_cierra(self):
        # f: el [encargo] con pregunta del asistente a un PM es obligación
        # abierta aunque el PM la haya ackeado sin responder.
        inbox.send(self.root, "PM-tests", "claude",
                   "[encargo] dime cuál de las dos prefieres: ¿A o B?", self.TARDE)
        inbox.ack(self.root, "PM-tests", ["M-1"])
        self.assertIn(("PM-tests", "M-1"), self.pares())

    def test_encargo_sin_pregunta_no_exige(self):
        inbox.send(self.root, "PM-tests", "claude",
                   "[encargo] revisa el gate cuando puedas", self.TARDE)
        inbox.ack(self.root, "PM-tests", ["M-1"])
        self.assertEqual(self.pares(), [])

    def test_decision_dueno_del_asistente_no_exige_pero_la_del_pm_si(self):
        # Enmienda 1 (regresión #797): lo que claude manda es respuesta dada;
        # lo que un PM manda al buzón del asistente sigue exigiendo respuesta.
        inbox.send(self.root, "PM-calidad", "claude", "[decisión-dueño] aprobado", self.TARDE)
        inbox.ack(self.root, "PM-calidad", ["M-1"])
        self.assertEqual(self.pares(), [])
        inbox.send(self.root, "claude", "PM-calidad", "[decisión-dueño] subir el cupo", self.TARDE)
        self.assertIn(("claude", "M-1"), self.pares())


if __name__ == "__main__":
    unittest.main()
