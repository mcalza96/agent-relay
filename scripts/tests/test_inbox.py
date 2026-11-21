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
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))
import inbox  # noqa: E402

T0 = "2026-10-30 00:40 -0300"


def make_opencode_db(path, sessions):
    """Base sqlite mínima de opencode: sessions es [(sid, root, pm, t, parent)] donde cada
    sesión top-level corrió `inbox.py read <root> <pm>` (misma forma que wake espera)."""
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

    def tearDown(self):
        self.tmp.cleanup()

    def test_send_creates_the_mailbox_and_numbers_messages(self):
        self.assertEqual(inbox.send(self.root, "PM-ui", "PM-ui-2", "SIM-26 closed", T0), "M-1")
        self.assertEqual(inbox.send(self.root, "PM-ui", "PO", "second", T0), "M-2")
        ms = inbox.messages(self.root, "PM-ui")
        self.assertEqual([(m.id, m.sender, m.text, m.read) for m in ms],
                         [("M-1", "PM-ui-2", "SIM-26 closed", "unread"),
                          ("M-2", "PO", "second", "unread")])

    # Candado 2026-11-04: archivar saca filas del buzón vivo; el id siguiente no puede repetir
    # uno archivado (M-192 quedó dos veces en PO). PM-ui-2 no cuenta para PM-ui.
    def test_id_no_repite_uno_archivado(self):
        arch = os.path.join(self.root, "archivo")
        os.makedirs(arch)
        for name, mid in (("PM-ui-2026-10.md", 7), ("PM-ui-rescate-2026-11-04.md", 9), ("PM-ui-2-2026-10.md", 50)):
            with open(os.path.join(arch, name), "w", encoding="utf-8") as f:
                f.write(inbox.HEADER.format(pm="x") + inbox.Message(f"M-{mid}", "PO", T0, "x", T0).row() + "\n")
        self.assertEqual(inbox.send(self.root, "PM-ui", "PO", "nuevo", T0), "M-10")
        self.assertEqual(inbox.send(self.root, "PM-ui-2", "PO", "nuevo", T0), "M-51")

    def test_pipes_and_newlines_survive(self):
        inbox.send(self.root, "PM-ui", "PO", "a | b\nc", T0)
        self.assertEqual(inbox.messages(self.root, "PM-ui")[0].text, "a \\| b c")
        self.assertIn("a | b c", inbox.read(self.root, "PM-ui"))

    def test_ack_marks_read_and_reports_unknown_ids(self):
        inbox.send(self.root, "PM-ui", "PO", "one", T0)
        inbox.send(self.root, "PM-ui", "PO", "two", T0)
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
        inbox.send(self.root, "PM-ui", "PO", "nuevo", T0)
        self.assertEqual(inbox.ack(self.root, "PM-ui", ["M-7", "M-8", "M-99"]), ["M-99"])

    # Candado buzon-propio: cada sesión ve solo su propio buzón. Con no leídos en PM-a y
    # PM-b, pending(root, "PM-a") menciona PM-a y nunca PM-b.
    def test_pending_solo_el_buzon_propio(self):
        self.assertEqual(inbox.pending(self.root, "PM-a"), "")
        inbox.send(self.root, "PM-a", "PO", "one", T0)
        inbox.send(self.root, "PM-b", "PO", "x", T0)
        out = inbox.pending(self.root, "PM-a")
        self.assertIn("[inbox] PM-a: 1 sin leer (M-1)", out)
        self.assertNotIn("PM-b", out)
        self.assertNotIn("If you are", out)

    def test_pending_sin_identidad_o_buzon_ajeno_no_imprime_nada(self):
        inbox.send(self.root, "PM-a", "PO", "one", T0)
        self.assertEqual(inbox.pending(self.root, None), "")
        self.assertEqual(inbox.pending(self.root, ""), "")
        self.assertEqual(inbox.pending(self.root, "NoExiste"), "")

    # Los buzones PO y PM-* se resuelven solo por el registro (.pm-sessions.json, siempre
    # activo); estos candados prueban la heurística, que sigue rigiendo para los demás buzones.
    def test_buzon_propio_orden_env_sesion_titulo_nada(self):
        inbox.send(self.root, "rev-a", "PO", "one", T0)
        inbox.send(self.root, "rev-b", "PO", "x", T0)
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
        inbox.send(self.root, "rev-a", "PO", "one", T0)
        inbox.send(self.root, "rev-b", "PO", "x", T0)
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
        inbox.send(self.root, "rev-a", "PO", "one", T0)
        inbox.send(self.root, "rev-b", "PO", "x", T0)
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
        inbox.send(self.root, "rev-a", "PO", "one", T0)
        otro = os.path.join(self.tmp.name, "otro")
        os.makedirs(otro)
        inbox.send(otro, "rev-a", "PO", "otra", T0)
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
        inbox.send(self.root, "rev-po", "X", "one", T0)
        inbox.send(self.root, "rev-a", "X", "x", T0)
        inbox.send(self.root, "rev-b", "X", "y", T0)
        db_path = os.path.join(self.tmp.name, "opencode.db")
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
        self.assertIn(".wakes.log", src)

    def test_sin_db_sin_env_sin_titulo_vacio_y_exit_0(self):
        inbox.send(self.root, "PM-a", "PO", "one", T0)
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
        inbox.send(self.root, "PM-ui", "PO", "old", T0)
        inbox.send(self.root, "PM-ui", "PO", "read", T0)
        inbox.ack(self.root, "PM-ui", ["M-2"])
        later = datetime.datetime.strptime("2026-10-30 06:40 -0300", inbox.FMT)
        flags = inbox.check(self.root, 4, later)
        self.assertEqual(flags, ["PM-ui: M-1 from PO unread for 6 h"])
        self.assertEqual(inbox.check(self.root, 8, later), [])

    def test_bad_names_are_refused(self):
        with self.assertRaises(ValueError):
            inbox.send(self.root, "../etc", "PO", "x")
        self.assertEqual(run(["send", self.root, "--to", "PM ui", "--from", "PO", "x"])[0], 2)

    # Candado DREAM-F8: --msg es alias del texto posicional (los prompts DREAM lo usan);
    # error si vienen ambos o ninguno. El posicional sigue funcionando (no-regresión).
    def test_send_msg_es_alias_del_texto(self):
        self.assertEqual(run(["send", self.root, "--to", "PM-a", "--from", "PO",
                              "--msg", "hola alias"]), (0, "M-1\n"))
        self.assertEqual([m.text for m in inbox.messages(self.root, "PM-a")], ["hola alias"])

    def test_send_msg_y_texto_ambos_o_ninguno_falla(self):
        self.assertEqual(run(["send", self.root, "--to", "PM-a", "--from", "PO",
                              "--msg", "x", "y"])[0], 2)
        self.assertEqual(run(["send", self.root, "--to", "PM-a", "--from", "PO"])[0], 2)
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
            return inbox.main(["send", self.root, "--to", buzon, "--from", "PM-a", "encargo"])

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
            self.assertEqual([m.text for m in inbox.messages(self.root, "dev-real")], ["encargo"])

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
                    self.assertEqual(run(["send", self.root, "--to", buzon, "--from", "PM-a", "encargo"]),
                                     (0, "M-1\n"))
                    self.assertEqual([m.text for m in inbox.messages(self.root, buzon)], ["encargo"])

    def test_send_sin_lanzamiento_solo_rechaza_dev(self):
        for buzon in ("PM-a", "PO", "claude", "codex"):
            with self.subTest(buzon=buzon):
                self.assertEqual(run(["send", self.root, "--to", buzon, "--from", "PM-a", "aviso"]),
                                 (0, "M-1\n"))
        with mock.patch.dict(os.environ, {"OPENCODE_DB": os.path.join(self.tmp.name, "sin.db")}):
            self.assertEqual(run(["send", self.root, "--to", "dev-a", "--from", "PM-a", "aviso"]),
                             (2, ""))
        self.assertFalse(os.path.exists(inbox.path_of(self.root, "dev-a")))
        self.assertEqual(inbox.send(self.root, "PM-a", "lanzador", "terminó"), "M-2")

    def test_concurrent_sends_keep_every_message(self):
        threads = [threading.Thread(target=inbox.send, args=(self.root, "PM-ui", f"PM-{i}", "x"))
                   for i in range(20)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        ids = [m.id for m in inbox.messages(self.root, "PM-ui")]
        self.assertEqual(sorted(ids, key=lambda i: int(i[2:])), [f"M-{i}" for i in range(1, 21)])

    def test_cli_round_trip_and_hook(self):
        self.assertEqual(run(["send", self.root, "--to", "PM-a", "--from", "PO", "hi"]),
                         (0, "M-1\n"))
        self.assertEqual(run(["send", self.root, "--to", "PM-b", "--from", "PO", "hey"]),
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
            inbox.send(self.root, "PM-a", "PO", "otro")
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
        self.assertEqual(run(["ack", self.root, "PM-a", "M-1"]), (0, "ok\n"))  # repetir el ack no falla
        self.assertEqual(run(["ack", self.root, "PM-a", "M-9"])[0], 2)  # un id que nunca existió sí
        # EJEC-DP: check muestra el diagnóstico por buzón y cierra con ok si no hay flags.
        code, out = run(["check", self.root])
        self.assertEqual(code, 0)
        self.assertIn("PM-a:", out)
        self.assertIn("ultimo wake:", out)
        self.assertTrue(out.endswith("ok\n"))

    def test_inbox_js_pasa_titulo_y_sesion_a_pending(self):
        # Candado de superficie: si inbox.js vuelve a llamar pending sin el título o sin el
        # sessionID, la sesión pierde su identidad y el aviso general sobra; este test lo delata.
        js = os.path.join(os.path.dirname(__file__), "..", "..", "adapters", "opencode", "inbox.js")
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

class RelevadaTest(unittest.TestCase):
    """SESION-RELEVADA (2026-11-20): `inbox.py relevada` dice si una sesión PM/PO
    fue reemplazada. La registrada pasa, la vieja se marca con la vigente, el
    resto es ajeno y pasa."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({"PM-ejecutable": {"harness": "opencode", "id": "ses_NEW"}}, f)
        with open(os.path.join(self.root, "PM-ejecutable.md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-ejecutable"))
        self.db = os.path.join(self.tmp.name, "opencode.db")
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


class CierrePendienteTest(unittest.TestCase):
    """CIERRE-PENDIENTE (bug M-1680, caso PR 91): el aviso «PR sin merge» pedia
    algo imposible cuando el pr_head ya estaba en main. Mergeada -> aviso de
    cierre pendiente con su comando; no mergeada -> espera igual que antes."""

    MAIN = "a" * 40
    HEAD = "b" * 40

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def _corre(self, entregas, lineas=(), head_en_main=None, linea_en_main=None,
               umbral=30):
        recibo = os.path.join(self.tmp.name, "entrega.delivery")
        with open(recibo, "w", encoding="utf-8") as f:
            f.write("{}\n")
        hoy = datetime.datetime.now().astimezone()
        pasado = hoy.timestamp() - (umbral + 10) * 60
        os.utime(recibo, (pasado, pasado))
        abiertas = [(pid, recibo, datos, pm, ticket)
                    for pid, datos, pm, ticket in entregas]
        with mock.patch.object(inbox, "_entregas_abiertas", return_value=abiertas), \
             mock.patch.object(inbox, "_lineas_abiertas", return_value=list(lineas)), \
             mock.patch.object(inbox, "_linea_en_main", return_value=linea_en_main), \
             mock.patch.object(inbox, "_head_en_main",
                               side_effect=lambda p, h: head_en_main
                               if (p and h) else None) as head, \
             mock.patch.object(inbox, "_pms_libres", return_value=[]), \
             mock.patch.object(inbox, "_archivos_pr_por_pm", return_value={}), \
             mock.patch.object(inbox.umbrales, "leer",
                               return_value={"po_espera_min": umbral}):
            estado: dict = {}
            lineas_out, _flags = inbox._oportunidades(self.root, "gestion", hoy,
                                                     None, estado, [], {})
        return lineas_out, head

    def _entrega(self, **mas):
        datos = {"id": "T-1--PM-a--1", "pr": 91, "pr_head": self.HEAD,
                 "project": "/repo", "linea": "L-91"}
        datos.update(mas)
        return ("T-1--PM-a--1", datos, "PM-a", "T-1")

    # Candado: pr_head en main -> cierre pendiente con su comando, sin espera.
    def test_pr_mergeada_avisa_cierre_pendiente(self):
        out, head = self._corre([self._entrega()], head_en_main=self.MAIN)
        self.assertEqual(len(out), 1)
        self.assertIn("cierre pendiente", out[0])
        self.assertIn("--linea L-91", out[0])
        self.assertIn(f"--integrado {self.MAIN}", out[0])
        self.assertIn("--sincronizar", out[0])
        self.assertNotIn("sin merge", out[0])
        head.assert_called_with("/repo", self.HEAD)

    # Candado: pr_head fuera de main -> el aviso de espera sigue igual.
    def test_pr_no_mergeada_sigue_avisando_espera(self):
        out, _head = self._corre([self._entrega()], head_en_main=None)
        self.assertEqual(len(out), 1)
        self.assertIn("espera: PR #91", out[0])
        self.assertIn("sin merge", out[0])
        self.assertNotIn("cierre pendiente", out[0])

    # Candado: sin pr_head no se consulta main y la espera sigue igual.
    def test_sin_pr_head_no_consulta_main(self):
        datos = {"id": "T-1--PM-a--1", "pr": 91, "project": "/repo", "linea": "L-91"}
        out, head = self._corre([("T-1--PM-a--1", datos, "PM-a", "T-1")],
                                head_en_main=self.MAIN)
        self.assertEqual(len(out), 1)
        self.assertIn("espera: PR #91", out[0])
        head.assert_called_with("/repo", "")

    # Candado: si la linea ya aviso su cierre, la entrega no duplica el aviso.
    def test_linea_ya_avisada_no_duplica(self):
        linea = {"linea": "L-91", "branch": "b", "project": "/repo",
                 "base": "c0ffee", "pm": "PM-a", "status": "open"}
        out, _head = self._corre([self._entrega()], lineas=[linea],
                                 head_en_main=self.MAIN, linea_en_main=self.MAIN)
        cierres = [l for l in out if "cierre pendiente" in l]
        self.assertEqual(len(cierres), 1)
        self.assertFalse([l for l in out if "sin merge" in l])

    # Candado: entrega con PR mergeada pero sin linea cierra por pedido.
    def test_pr_mergeada_sin_linea_cierra_por_pedido(self):
        entrega = self._entrega()
        entrega[1].pop("linea")
        out, _head = self._corre([entrega], head_en_main=self.MAIN)
        self.assertEqual(len(out), 1)
        self.assertIn("cierre pendiente", out[0])
        self.assertIn("--pedido T-1--PM-a--1", out[0])
        self.assertIn(f"--integrado {self.MAIN}", out[0])


if __name__ == "__main__":
    unittest.main()
