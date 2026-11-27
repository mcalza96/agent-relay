import datetime
import fcntl
import io
import json
import os
import plistlib
import sqlite3
import sys
import tempfile
import time
import unittest
from contextlib import redirect_stderr, redirect_stdout
from functools import partial
from unittest import mock
from integracion import salta_en_rapido

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import barrido  # noqa: E402
import barrido_lider  # noqa: E402
import proyectos  # noqa: E402
import types  # noqa: E402
import umbrales  # noqa: E402
import inbox  # noqa: E402
import wake  # noqa: E402
import wake_nucleo

# El modulo puerto opencode (R2 M-432): plist vive ahi. Se obtiene por el
# loader cacheado de wake: un solo objeto en el proceso.
puerto_opencode = wake._puerto_mod()


@salta_en_rapido
class WakeTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root)
        # El checkout principal: las sesiones de PO/PM solo valen ahí (pm_sessions.home).
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        self._db_antes = wake.DB
        wake.DB = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(wake.DB)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
            " time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        self.sent = []

    def tearDown(self):
        self.db.close()
        wake.DB = self._db_antes
        self.tmp.cleanup()

    def session(self, sid, command, t, parent=None, busy=False, to=None):
        self.db.execute("insert into session_v2 values (?,?,?,null,?,?,?)",
                        (sid, parent, self.project, 2 if busy else 1, 1 if busy else 2, t * 1000))
        if to:
            self.db.execute("insert into session_message values (?,'user',?,?)",
                            (sid, t - 0.5, json.dumps({"content": [{"type": "text", "text": f"TO: {to} (opencode)"}]})))
        tool = {"type": "tool", "state": {"input": {"command": command},
                                          "content": [{"type": "text", "text": "output"}]}}
        self.db.execute("insert into session_message values (?,'assistant',?,?)",
                        (sid, t, json.dumps({"content": [tool]})))
        self.db.commit()
        if parent is None:
            for pm in ("PO", "PM-ui", "PM-calidad", "PM-auditoria"):
                if sid in wake.find_all_sessions(self.db, self.root, pm):
                    self.register(self.root, pm, sid)
                    break

    def register(self, root, pm, sid):
        wake.pm_sessions.save(root, {**wake.pm_sessions.registry(root), pm: {"id": sid}})

    def send(self, sid, text):
        self.sent.append((sid, text))

    def wake(self, **kw):
        return wake.run(self.root, "PM-ui", send=self.send, **kw)

    def test_alerta_rota_no_impide_despertar(self):
        from unittest.mock import patch
        self.session("ses_ui", "python3 inbox.py read inbox PM-ui", 1)
        inbox.send(self.root, "PM-ui", "PO", '[aviso] tarea')
        with patch.object(wake_nucleo, "_stale_bloqueos", side_effect=OSError("log roto")):
            self.wake()
        self.assertEqual([s for s, _ in self.sent], ["ses_ui"])

    def test_finds_the_session_that_read_via_relay(self):
        # RELAY-CLI: la sesión que leyó por relay vale igual que por el .py directo.
        self.session("ses_direct", f"python3 /x/skill/scripts/inbox.py read {self.root} PM-ui", 1)
        self.session("ses_relay", f"python3 /x/skill/scripts/relay.py inbox read {self.root} PM-ui", 2)
        self.session("ses_relay_bare", f"relay inbox read {self.root} PM-ui", 3)
        self.assertEqual(wake.find_all_sessions(self.db, self.root, "PM-ui"),
                         ["ses_relay_bare", "ses_relay", "ses_direct"])

    def test_has_inbox_send_counts_relay_form(self):
        # RELAY-CLI: `relay inbox send` cuenta como send propio, igual que el .py directo.
        self.session("ses_direct", f"python3 /x/skill/scripts/inbox.py send {self.root} --to PO --from X", 1)
        self.session("ses_relay", f"python3 /x/skill/scripts/relay.py inbox send {self.root} --to PO --from X", 2)
        self.assertTrue(wake._has_inbox_send(self.db, "ses_direct", "PO"))
        self.assertTrue(wake._has_inbox_send(self.db, "ses_relay", "PO"))
        self.assertFalse(wake._has_inbox_send(self.db, "ses_relay", "PM-otro"))

    def test_ultimo_turno_shell_cuenta_forma_relay(self):
        # RELAY-CLI: `relay inbox send` cuenta como evidencia del turno, igual que el .py directo.
        # (La ruta del adapter retirado distinguía --to; el puerto trae los comandos
        # corridos y el núcleo trata cualquier `inbox send` como entrega.)
        self.session("ses_direct", f"python3 /x/skill/scripts/inbox.py send {self.root} --to PO --from X", 1)
        self.session("ses_relay", f"python3 /x/skill/scripts/relay.py inbox send {self.root} --to PO --from X", 2)
        h = puerto_opencode.crear(self.root, db_path=wake.DB)
        self.assertIn(f"python3 /x/skill/scripts/inbox.py send {self.root} --to PO --from X",
                      h.ultimo_turno("ses_direct")["shell"])
        self.assertIn(f"python3 /x/skill/scripts/relay.py inbox send {self.root} --to PO --from X",
                      h.ultimo_turno("ses_relay")["shell"])
        self.session("ses_ui", "python3 inbox.py read inbox PM-ui", 1)        # relative path
        self.session("ses_ui2", "python3 inbox.py read inbox/ PM-ui-2", 2)    # another mailbox
        self.session("ses_dev", f"inbox.py read {self.root} PM-ui", 3, parent="ses_ui")
        self.session("ses_other", "inbox.py read /elsewhere/inbox PM-ui", 4)  # another project
        pending = {"type": "tool", "state": {"input": {"command": "inbox.py pending inbox"},
                   "content": [{"type": "text", "text": f"inbox.py read {self.root} PM-ui"}]}}
        self.session("ses_pending", "true", 5)                                 # output only
        self.db.execute("insert into session_message values ('ses_pending','assistant',6,?)",
                        (json.dumps({"content": [pending]}),))
        self.db.commit()
        inbox.send(self.root, "PM-ui", "PO", '[aviso] SIM-26 closed')
        self.assertEqual(self.wake(), "nothing new unread")
        self.assertEqual([s for s, _ in self.sent], ["ses_ui"])
        self.assertIn("M-1", self.sent[0][1])

    def test_another_pm_reading_the_mailbox_does_not_take_it(self):
        # 2026-10-30: PM-grupos read PM-ui's mailbox to check on it, was the newest reader,
        # and got PM-ui's wakes; PM-ui never woke.
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.session("ses_grupos", f"inbox.py read {self.root} PM-ui", 2, to="PM-grupos")
        inbox.send(self.root, "PM-ui", "PO", '[aviso] R-9')
        self.wake()
        self.assertEqual([s for s, _ in self.sent], ["ses_ui"])

    def test_identidad_inicial_no_confunde_prefijos_ni_instrucciones(self):
        cases = [("Eres el PO.", "PO"), ("Eres PO-test.", None),
                 ("Eres PO.otro.", None), ("Eres un experto. Ejemplo TO: PM-ui", None),
                 ("Eres PM-ui-2. Lee tu buzón.", "PM-ui-2"),
                 ("TO: PM-ui. Lee tu buzón.", "PM-ui")]
        for i, (text, expected) in enumerate(cases):
            self.db.execute("insert into session_message values (?,'user',1,?)",
                            (str(i), json.dumps({"text": text})))
            with self.subTest(text=text):
                self.assertEqual(wake._addressee(self.db, str(i)), expected)

    def test_relevo_eres_no_se_apropia_de_otro_buzon(self):
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.session("ses_aud", f"inbox.py read {self.root} PM-ui", 2)
        self.db.execute("insert into session_message values ('ses_aud','user',1.5,?)",
                        (json.dumps({"text": '\"Eres PM-auditoría. Ejecuta: inbox.py read inbox PM-auditoria\"'}),))
        self.db.commit()
        self.assertEqual(wake._addressee(self.db, "ses_aud"), "PM-auditoria")
        self.assertEqual(wake.find_all_sessions(self.db, self.root, "PM-ui"), ["ses_ui"])
        self.db.execute("insert into session_message values ('ses_aud','assistant',3,?)",
                        (json.dumps({"content": [{"type":"tool", "state":{"input":{"command":f"inbox.py read {self.root} PM-auditoria"}}}]}),))
        self.db.commit()
        self.assertEqual(wake.find_all_sessions(self.db, self.root, "PM-auditoria"), ["ses_aud"])

    def test_a_session_that_signs_as_another_pm_does_not_take_it(self):
        # 2026-11-03: the owner opened the PO by hand («toma el papel de PO…», no TO:). It read
        # PM-ui's mailbox to check on it, was the newest reader, and got PM-ui's wakes from 14:55
        # on; PM-ui, PM-ui-2 and PM-ui-3 never woke. It signs its sends `--from PO`.
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1)
        self.session("ses_po", f"inbox.py read {self.root} PM-ui", 2)
        tool = {"type": "tool", "state": {"input": {"command": "inbox.py send --to PM-ui --from PO inbox 'R-9'"}}}
        self.db.execute("insert into session_message values ('ses_po','assistant',3,?)",
                        (json.dumps({"content": [tool]}),))
        self.db.commit()
        self.register(self.root, "PM-ui", "ses_ui")
        inbox.send(self.root, "PM-ui", "PO", '[aviso] R-9')
        self.wake()
        self.assertEqual([s for s, _ in self.sent], ["ses_ui"])

    def test_a_wake_that_went_to_another_session_is_sent_again(self):
        # 2026-11-03: M-57..M-59 woke the PO in PM-ui's place; once routing was right, the log
        # still said they were woken, and PM-ui would never have heard of them.
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        inbox.send(self.root, "PM-ui", "PO", '[aviso] R-9')
        wake_nucleo.log(self.root, "PM-ui", "woke ses_po for M-1")
        self.wake()
        self.assertEqual([s for s, _ in self.sent], ["ses_ui"])
        self.sent.clear()
        self.wake()
        self.assertEqual(self.sent, [])

    def test_a_read_from_before_the_move_still_finds_the_pm(self):
        # 2026-11-05 13:13: after gestion/ moved to a sibling repo, PM-calidad had only read
        # proj/gestion/inbox (gone); every wake said «no opencode session» and it never woke.
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        nuevo = os.path.join(self.tmp.name, "proj-gestion", "inbox")
        os.makedirs(nuevo)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write(f'gestion = "{os.path.dirname(nuevo)}"\n')
        viejo = os.path.join(self.project, "gestion", "inbox")
        self.session("ses_ui", f"inbox.py read {viejo} PM-ui", 1)
        self.session("ses_otro", f"inbox.py read {self.tmp.name}/otro/inbox PM-ui", 2)  # other project
        self.assertEqual(wake.find_all_sessions(self.db, nuevo, "PM-ui"), ["ses_ui"])
        self.session("ses_repo", f"inbox.py read {self.project} PM-ui", 3)  # the repo as argument
        self.assertEqual(wake.find_all_sessions(self.db, nuevo, "PM-ui"), ["ses_repo", "ses_ui"])

    def test_to_counts_only_when_it_opens_the_prompt(self):
        # 2026-11-02: a PM's relaunch prompt said "launch devs with `TO: dev R-<n>`"; read anywhere,
        # that made it a dev session, and the wakes kept going to the stuck old session.
        self.session("ses_old", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.session("ses_new", f"inbox.py read {self.root} PM-ui", 2)
        self.db.execute("insert into session_message values ('ses_new','user',1.5,?)",
                        (json.dumps({"text": "Eres PM-ui. Lanza devs con `TO: dev R-<n>`."}),))
        self.db.commit()
        inbox.send(self.root, "PM-ui", "PO", '[aviso] R-9')
        self.wake()
        self.assertEqual([s for s, _ in self.sent], ["ses_new"])

    def test_accent_in_the_prompt_is_the_same_pm(self):
        self.session("ses_aud", f"inbox.py read {self.root} PM-auditoria", 1, to="PM-auditoría")
        inbox.send(self.root, "PM-auditoria", "PO", '[aviso] MON-2')
        wake.run(self.root, "PM-auditoria", send=self.send)
        self.assertEqual([s for s, _ in self.sent], ["ses_aud"])

    def test_duplicate_reader_does_not_take_registered_mailbox(self):
        self.session("ses_original", f"inbox.py read {self.root} PM-ui", 1)
        self.session("ses_duplicate", f"inbox.py read {self.root} PM-ui", 2)
        self.register(self.root, "PM-ui", "ses_original")
        inbox.send(self.root, "PM-ui", "PO", '[aviso] encargo')
        self.wake()
        self.assertEqual([sid for sid, _ in self.sent], ["ses_original"])

    def test_missing_registered_session_leaves_mail_unread(self):
        self.session("ses_duplicate", f"inbox.py read {self.root} PM-ui", 1)
        self.register(self.root, "PM-ui", "ses_missing")
        inbox.send(self.root, "PM-ui", "PO", '[aviso] encargo')
        self.assertIn("no opencode session registered", self.wake())
        self.assertTrue(inbox.messages(self.root, "PM-ui")[0].unread)
        self.assertEqual(self.sent, [])

    def test_duplicate_does_not_get_registered_mail_in_context(self):
        self.session("ses_original", f"inbox.py read {self.root} PM-ui", 1)
        self.session("ses_duplicate", f"inbox.py read {self.root} PM-ui", 2)
        self.register(self.root, "PM-ui", "ses_original")
        self.assertEqual(inbox.buzon_propio(self.root, "PM-ui", "ses_original", wake.DB), "PM-ui")
        self.assertIsNone(inbox.buzon_propio(self.root, "PM-ui", "ses_duplicate", wake.DB))

    def foco(self):
        lines = os.path.join(self.project, "focus", "lines")
        os.makedirs(lines)
        with open(os.path.join(self.project, "focus", "PROJECT.md"), "w") as f:
            f.write("# Focus of project P\n\nobjetivo del proyecto\n")
        with open(os.path.join(lines, "ui.md"), "w") as f:
            f.write("# Focus of line ui\n\n**State:** active\n\nmandato de ui\n")
        with open(os.path.join(lines, "calidad-x.md"), "w") as f:
            f.write("# Focus of line calidad-x\n\n**PM:** PM-calidad\n**State:** active\n\nmandato de calidad\n")

    def test_sesion_nueva_recibe_proyecto_y_su_linea(self):
        self.foco()
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1)
        inbox.send(self.root, "PM-ui", "PO", '[aviso] encargo')
        self.wake()
        texto = self.sent[0][1]
        self.assertIn(wake.FOCO_MARK, texto)
        self.assertIn("objetivo del proyecto", texto)
        self.assertIn("mandato de ui", texto)
        self.assertNotIn("mandato de calidad", texto)

    def test_foco_solo_tras_compactar_y_una_vez(self):
        self.foco()
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        inbox.send(self.root, "PM-ui", "PO", '[aviso] uno')
        self.wake()
        self.assertNotIn(wake.FOCO_MARK, self.sent[-1][1])  # sesión con historia, sin compactar
        self.db.execute("insert into session_message values ('ses_ui','compaction',5,'{}')"); self.db.commit()
        inbox.send(self.root, "PM-ui", "PO", '[aviso] dos')
        self.wake()
        self.assertIn("mandato de ui", self.sent[-1][1])
        self.db.execute("insert into session_message values ('ses_ui','user',6,?)",
                        (json.dumps({"text": self.sent[-1][1]}),)); self.db.commit()
        inbox.send(self.root, "PM-ui", "PO", '[aviso] tres')
        self.wake()
        self.assertNotIn(wake.FOCO_MARK, self.sent[-1][1])  # ya la recibió después de compactar

    def test_po_recibe_el_proyecto_y_un_pm_sin_linea_el_aviso(self):
        self.foco()
        self.assertIn("objetivo del proyecto", wake.focus.anchor_pm(os.path.join(self.project, "focus"), "PO"))
        self.assertNotIn("no tiene línea", wake.focus.anchor_pm(os.path.join(self.project, "focus"), "PO"))
        sin = wake.focus.anchor_pm(os.path.join(self.project, "focus"), "PM-auditoria")
        self.assertIn("PM-auditoria no tiene línea", sin)
        self.assertIn("mandato de calidad", wake.focus.anchor_pm(os.path.join(self.project, "focus"), "PM-calidad"))

    def test_failed_dispatch_can_retry(self):
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1)
        inbox.send(self.root, "PM-ui", "PO", '[aviso] encargo')

        def fail(sid, text):
            raise RuntimeError("servicio no disponible")

        self.assertIn("wake not sent", wake.run(self.root, "PM-ui", send=fail))
        self.wake()
        self.assertEqual([sid for sid, _ in self.sent], ["ses_ui"])

    def test_wakes_again_only_for_new_ids(self):
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1)
        inbox.send(self.root, "PM-ui", "PO", '[aviso] one')
        self.wake()  # the PM read M-1 but did not ack it (it waits on someone): no loop
        self.assertEqual(self.wake(), "nothing new unread")  # a later change (an ack) wakes nobody
        self.assertEqual(len(self.sent), 1)
        inbox.send(self.root, "PM-ui", "PO", '[aviso] two')
        texts = []
        wake.run(self.root, "PM-ui",
                 send=lambda sid, text: texts.append(text) or
                 (len(texts) == 1 and inbox.send(self.root, "PM-ui", "PO", '[aviso] three')))
        self.assertEqual(len(texts), 2)  # M-3 arrived during the M-2 turn: one more
        self.assertIn("(M-1, M-2, M-3)", texts[1])

    def test_the_po_wakes_when_it_stops_with_everything(self):
        # Dueño 2026-11-05, «vamos»: que los mensajes le lleguen cuando esté detenido, no cada 2 min.
        # Dueño 2026-11-24 (DESPERTAR-SIN-ESPERA): ocupado no espera, registra busy y termina;
        # el reintento lo hace la siguiente pasada, que lleva todo junto.
        self.assertFalse(any(hasattr(wake, a) for a in ("DEBOUNCE", "HOLD", "URGENT", "held")))
        self.session("ses_po", f"inbox.py read {self.root} PO", 1)
        inbox.send(self.root, "PO", "PM-ui", "[listo] SIM-1")
        wake.run(self.root, "PO", send=self.send)  # idle: at once, no timer
        self.assertEqual(len(self.sent), 1)
        self.sent.clear()
        self.db.execute("update session_v2 set time_busy = 3, time_idle = 2")  # working
        self.db.commit()
        inbox.send(self.root, "PO", "PM-ui", "[aviso] rutina")
        inbox.send(self.root, "PO", "PM-ui", "[bloqueo] falta la base")
        real = wake.time.sleep
        wake.time.sleep = lambda _: (_ for _ in ()).throw(AssertionError("no debe dormir"))
        try:
            linea = wake.run(self.root, "PO", send=self.send)
        finally:
            wake.time.sleep = real
        self.assertTrue(linea.startswith("busy: ses_po"))  # termina al tiro, sin entregar
        self.assertEqual(self.sent, [])
        self.assertTrue(all(m.unread for m in inbox.messages(self.root, "PO")))
        self.db.execute("update session_v2 set time_busy = 3, time_idle = 4")  # stopped
        self.db.commit()
        wake.run(self.root, "PO", send=self.send)
        self.assertEqual(len(self.sent), 1)                 # one turn when it stopped
        self.assertIn("M-2, M-3", self.sent[0][1])          # with everything unread

    def test_other_mailboxes_are_not_held(self):
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1)
        inbox.send(self.root, "PM-ui", "PO", '[aviso] un aviso')
        self.wake()
        self.assertEqual(len(self.sent), 1)

    def test_cap_busy_missing_and_lock(self):
        inbox.send(self.root, "PM-ui", "PO", '[aviso] one')
        wake.pm_sessions.save(self.root, {})
        self.assertTrue(self.wake().startswith("skipped: no opencode session registered"))
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, busy=True)
        self.assertTrue(self.wake().startswith("busy: ses_ui"))
        self.db.execute("update session_v2 set time_busy = 1, time_idle = 2")
        self.db.commit()
        for i in range(3):
            self.wake()
            inbox.send(self.root, "PM-ui", "PO", "[aviso] " + (f"next {i}"))
        # Sin tope (dueño, 2026-11-04): el cuarto despertar en la hora también despierta.
        self.wake()
        self.assertEqual(len(self.sent), 4)
        self.assertFalse(hasattr(wake, "CAP"))
        with open(os.path.join(self.root, ".wake-PM-ui.lock"), "w") as held:
            fcntl.flock(held, fcntl.LOCK_EX)
            self.assertEqual(self.wake(), "another waker is on it")


    def nudge(self, minutes):
        return wake.sweep(self.project, now=minutes * 60, send=self.send)

    def test_barrido_despierta_po_por_pr_aunque_no_haya_aviso_del_pm(self):
        from unittest.mock import patch
        self.session("ses_po", f"inbox.py read {self.root} PO", 1, to="PO")
        def scan(repo):
            if not inbox.messages(self.root, "PO"):
                inbox.send(self.root, "PO", "github", "[encargo] PR #5 HEAD aaaa listo para revisar")
                return ["PR #5 avisado"]
            return []
        with patch.object(wake.pr_watch, "scan", side_effect=scan):
            self.nudge(0)
            self.nudge(5)
        self.assertEqual([sid for sid, _ in self.sent], ["ses_po"])
        self.assertIn("M-1", self.sent[0][1])

    def test_po_ocupado_recibe_pr_al_quedar_idle_sin_nuevo_evento_github(self):
        from unittest.mock import patch
        self.session("ses_po", f"inbox.py read {self.root} PO", 1, to="PO", busy=True)
        inbox.send(self.root, "PO", "github", "[encargo] PR #5 pendiente")
        with patch.object(wake.pr_watch, "scan", return_value=[]):
            self.nudge(0)
            self.assertEqual(self.sent, [])
            self.assertTrue(inbox.messages(self.root, "PO")[0].unread)
            self.db.execute("update session_v2 set time_busy=1,time_idle=2 where id='ses_po'")
            self.db.commit()
            self.nudge(5)
        self.assertEqual([sid for sid, _ in self.sent], ["ses_po"])

    def test_sweep_nudges_an_idle_pm_once_per_idle_stretch(self):
        # 2026-11-02: PMs ended their turn with free dev slots and launchable tickets, and slept
        # until a message arrived.
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.session("ses_dev", f"inbox.py read {self.root} dev-R-1", 2, to="dev-R-1")
        # El empuje itera sobre inbox.mailboxes (archivos .md): sin archivo no
        # hay a quien empujar. Se deja el buzón creado pero sin no-leídos
        # (solo cabecera, sin filas: el próximo send será M-1) para probar
        # el timing puro del empuje sin que el despertar M-117 se dispare.
        with open(os.path.join(self.root, "PM-ui.md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-ui"))
        self.assertEqual(self.nudge(10), [])                  # idle 10 min: let it be
        self.assertEqual(len(self.nudge(25)), 1)               # devs are never nudged
        self.assertIn("Barrido automático: PM-ui lleva 25 min", self.sent[0][1])
        self.db.execute("insert into session_message values ('ses_ui','user',3,?)",
                        (json.dumps({"content": [{"type": "text", "text": self.sent[0][1]}]}),))
        self.db.commit()
        self.assertIn("already nudged", self.nudge(60)[0])    # it answered: wait for news
        self.assertEqual(len(self.sent), 1)
        self.db.execute("insert into session_message values ('ses_ui','user',4,'Automatic wake')")
        self.db.commit()
        self.nudge(90)                                         # something happened: nudge again
        self.assertEqual(len(self.sent), 2)
        self.db.execute("insert into session_message values ('ses_ui','user',5,?)",
                        (json.dumps({"content": [{"type": "text", "text": self.sent[1][1]}]}),))
        self.db.commit()
        # M-117: con no-leídos y sesión libre el sweep despierta al tiro,
        # sin esperar el umbral de idle (como barrer); el empuje no repite
        # (ya avisado) y solo el despertar entrega. Los devs nunca despiertan.
        inbox.send(self.root, "PM-ui", "PO", "[encargo] M-1 haz X")
        inbox.send(self.root, "dev-R-1", "PO", '[aviso] x')
        out = self.nudge(95)
        self.assertEqual(len(self.sent), 3)
        self.assertIn("M-1", self.sent[2][1])
        self.assertIn("woke ses_ui for M-1", self.wakes_log())

    def fail_turn(self, sid, t, message="reasoning `encrypted_content` was not issued"):
        self.db.execute("insert into session_message values (?,'idle',?,?)",
                        (sid, t, json.dumps({"outcome": "failed", "error": {"message": message}})))
        self.db.commit()

    def po(self):
        return [m.text for m in inbox.messages(self.root, "PO")]

    def test_a_pm_whose_turn_fails_is_reported_to_the_po_once(self):
        # 2026-11-02: PM-superficie and PM-calidad failed every wake for hours with a 400 while the
        # log said "woke" and "nudged"; 11 messages sat unread and nobody knew.
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        inbox.send(self.root, "PM-ui", "PO", '[aviso] one')
        failing = lambda sid, text: self.sent.append(sid) or self.fail_turn(sid, 10 + len(self.sent))
        self.assertIn("the turn failed", wake.run(self.root, "PM-ui", send=failing))
        self.assertEqual(len(self.po()), 1)
        self.assertIn("PM-ui no responde", self.po()[0])
        self.assertIn("encrypted_content", self.po()[0])
        self.assertIn("Tiene 1 sin leer", self.po()[0])

        self.assertIn("last turn failed", self.nudge(25)[0])   # same failed turn: not told twice
        self.assertEqual(len(self.po()), 1)
        self.assertEqual(len(self.sent), 1)                    # and the sweep does not nudge it

        self.fail_turn("ses_ui", 20)                           # a new failed turn: told again
        self.nudge(30)
        self.assertEqual(len(self.po()), 2)

    def test_a_failing_po_is_logged_but_never_alerts_itself(self):
        # 2026-11-13..16: each «PO no responde» woke the PO, its turn failed again and the next
        # alert followed: 673 in its mailbox. A PO that fails is logged; its inbox stays empty.
        self.session("ses_po", f"inbox.py read {self.root} PO", 1, to="PO")
        for t in (2, 3, 4):
            self.fail_turn("ses_po", t)
            self.assertEqual(wake.alert_failed(self.db, self.root, "PO", "ses_po"), f"failed ses_po {t}")
        self.assertEqual(self.po(), [])
        with open(wake_nucleo.log_path(self.root), encoding="utf-8") as f:
            self.assertEqual(sum("failed ses_po" in line for line in f), 3)

    def test_a_turn_that_ends_well_raises_no_alarm(self):
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.fail_turn("ses_ui", 2)
        self.db.execute("insert into session_message values ('ses_ui','idle',3,?)",
                        (json.dumps({"outcome": "succeeded"}),))
        self.db.commit()
        inbox.send(self.root, "PM-ui", "PO", '[aviso] one')
        self.assertEqual(self.wake(), "nothing new unread")
        self.assertEqual(self.po(), [])

    def test_a_pause_keeps_the_sweep_on_its_owner(self):
        # 2026-11-05: ORDEN-5 paused by bootout of the sweep. PM-calidad, the owner, went idle with
        # the pause on, nobody nudged it, and four PMs that failed to wake were never reported.
        self.session("ses_cal", f"inbox.py read {self.root} PM-calidad", 1, to="PM-calidad")
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 2, to="PM-ui")
        inbox.send(self.root, "PM-calidad", "PO", '[aviso] x')
        inbox.send(self.root, "PM-ui", "PO", '[aviso] x')
        with open(os.path.join(self.root, ".pausa"), "w") as f:
            f.write("PM-calidad ORDEN-5 filter-repo\n")
        self.assertEqual(inbox.pause(self.root), {"owner": "PM-calidad", "ticket": "ORDEN-5"})
        # M-117: el dueño con no-leídos y sesión libre despierta al tiro
        # (el empuje de idles lo salta: 3 min < pausa_idle_s).
        out = self.nudge(3)
        self.assertEqual([sid for sid, _ in self.sent], ["ses_cal"])
        self.assertIn("woke ses_cal for M-1", self.wakes_log())
        self.nudge(6)                                                          # owner: 5 min, not 20
        self.assertEqual([sid for sid, _ in self.sent], ["ses_cal", "ses_cal"])  # wake + solo el dueño
        self.assertIn("la pausa sigue activa (ORDEN-5)", self.sent[1][1])
        self.db.execute("insert into session_message values ('ses_cal','user',3,?)",
                        (json.dumps({"content": [{"type": "text", "text": self.sent[1][1]}]}),))
        self.db.commit()
        self.assertEqual(self.po(), [])
        self.nudge(16)                                                         # still idle: PO told
        out = self.nudge(30)                                                   # once per idle stretch
        self.assertTrue(any("PM-ui ses_ui: paused" in d for d in out), out)  # idle 30 min: held
        self.assertEqual(len(self.po()), 1, self.po())
        self.assertIn("Pausa activa (ORDEN-5) y su dueño PM-calidad", self.po()[0])
        self.assertEqual(len(self.sent), 2)
        self.fail_turn("ses_ui", 4)                                            # paused or not:
        self.nudge(31)                                                         # a failed PM is told
        self.assertTrue(any("PM-ui no responde" in m for m in self.po()), self.po())

    def test_a_pause_without_owner_is_reported_and_holds_everyone(self):
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        inbox.send(self.root, "PM-ui", "PO", '[aviso] x')
        open(os.path.join(self.root, ".pausa"), "w").close()                  # 2026-11-05: empty
        self.nudge(25)
        self.nudge(60)
        self.assertEqual(self.sent, [])
        self.assertEqual(len(self.po()), 1)
        self.assertIn(".pausa no dice quién la tiene", self.po()[0])

    def test_sweep_skips_busy_pms_but_wakes_retired_with_unread(self):
        # M-117: busy deja línea y no entrega (el reintento lo hace la
        # siguiente pasada); jubilada (stale) con no-leídos y sesión libre
        # despierta igual que barrer: el tope stale solo frena el empuje.
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui", busy=True)
        inbox.send(self.root, "PM-ui", "PO", '[aviso] x')
        self.assertEqual(self.nudge(25), ["PM-ui busy: ses_ui"])
        self.assertEqual(self.sent, [])
        self.db.execute("update session_v2 set time_busy = 1, time_idle = 2")
        self.db.commit()
        out = self.nudge(13 * 60)             # idle 13 h: jubilada para el empuje...
        self.assertIn("woke ses_ui for M-1", self.wakes_log())  # ...pero despierta igual
        self.assertEqual(len(self.sent), 1)

    def test_sweep_sesion_sin_idle_cuenta_desde_created(self):
        # RELEVO-SIN-WAKE: una sesión que nunca tuvo turno tiene time_idle NULL; el barrido
        # cuenta su idle desde time_created, nunca desde la época 0 (que la saltaba como stale).
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.db.execute("update session_v2 set time_busy = null, time_idle = null,"
                        " time_created = ? where id = 'ses_ui'", ((60 * 60 - 25 * 60) * 1000,))
        self.db.commit()
        inbox.send(self.root, "PM-ui", "PO", '[aviso] x')
        out = self.nudge(60)
        self.assertTrue(any("nudged after 25 min idle" in d for d in out), out)
        # M-117: además del empuje, el despertar lleva lo no-leído al tiro.
        self.assertEqual(len(self.sent), 2)
        self.assertIn("woke ses_ui for M-1", self.wakes_log())

    def test_sweep_sesion_nueva_sin_idle_espera(self):
        # Creada hace menos de idle_s: el empuje la espera, no la empuja...
        # pero con no-leídos y sesión libre despierta al tiro (M-117).
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.db.execute("update session_v2 set time_busy = null, time_idle = null,"
                        " time_created = ? where id = 'ses_ui'", ((60 * 60 - 5 * 60) * 1000,))
        self.db.commit()
        self.assertEqual(self.nudge(60), [])
        self.assertEqual(self.sent, [])
        inbox.send(self.root, "PM-ui", "PO", '[aviso] x')
        out = self.nudge(60)
        self.assertEqual([sid for sid, _ in self.sent], ["ses_ui"])
        self.assertIn("woke ses_ui for M-1", self.wakes_log())

    def test_sweep_sin_idle_ni_created_no_parte_de_epoca(self):
        # Sin ningún reloj el empuje la salta en vez de calcular el idle
        # desde la época 0; con no-leídos y sesión libre igual despierta
        # (M-117, como barrer, que no mira relojes).
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.db.execute("update session_v2 set time_busy = null, time_idle = null,"
                        " time_created = null where id = 'ses_ui'")
        self.db.commit()
        inbox.send(self.root, "PM-ui", "PO", '[aviso] x')
        out = self.nudge(60)
        self.assertFalse(any("nudged" in d for d in out), out)
        self.assertIn("woke ses_ui for M-1", self.wakes_log())
        self.assertEqual(len(self.sent), 1)

    def registra_pm(self, pm, sid):
        wake.pm_sessions.save(self.root, {**wake.pm_sessions.registry(self.root),
                                           pm: {"harness": "opencode", "id": sid}})

    def wakes_log(self):
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            return f.read()

    def test_sweep_despierta_no_leidos_con_sesion_libre_sin_esperar_idle(self):
        # M-117: el sweep despierta buzones registrados con no-leídos y
        # sesión libre aunque no cumplan el umbral de idle (como barrer:
        # el plist corría el barrido viejo, que nunca llamaba al reintento).
        # Sesión fresca (1 min): el empuje de idles la salta, el despertar
        # la lleva al tiro, sin esperar el umbral.
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.registra_pm("PM-ui", "ses_ui")
        self.db.execute("update session_v2 set time_busy = null, time_idle = null,"
                        " time_created = ? where id = 'ses_ui'", ((60 * 60 - 60) * 1000,))
        self.db.commit()
        inbox.send(self.root, "PM-ui", "PO", "[aviso] M-1 haz X")
        out = self.nudge(60)
        self.assertEqual([sid for sid, _ in self.sent], ["ses_ui"])
        self.assertIn("woke ses_ui for M-1", self.wakes_log())

    def test_sweep_sin_registro_no_despierta_no_leidos(self):
        # Paridad con barrer: sin registro el sweep no insiste cada pasada
        # (el empuje de idles sí corre; el despertar queda para hook+check).
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        wake.pm_sessions.save(self.root, {})  # session() auto-registra: se borra a propósito
        inbox.send(self.root, "PM-ui", "PO", "[aviso] M-1 haz X")
        out = self.nudge(60)
        # Sin registro no hay sesión (find_session) ni empuje ni wake.
        self.assertEqual(self.sent, [])
        self.assertFalse(any("woke" in d for d in out), out)

    def test_sweep_no_leido_con_ocupada_queda_para_el_siguiente_ciclo(self):
        # M-117: busy deja línea y no entrega; con la sesión libre la
        # pasada siguiente despierta con todo lo no leído junto.
        self.session("ses_ui", f"inbox.py read {self.root} PM-ui", 59 * 60,
                     to="PM-ui", busy=True)
        self.registra_pm("PM-ui", "ses_ui")
        inbox.send(self.root, "PM-ui", "PO", "[aviso] M-1 haz X")
        out = self.nudge(60)
        self.assertEqual(self.sent, [])
        self.assertTrue(any("PM-ui busy: ses_ui" in d for d in out), out)
        self.assertTrue(any(m.unread for m in inbox.messages(self.root, "PM-ui")))
        # Sesión libre y fresca: el empuje la salta y solo el despertar entrega.
        self.db.execute("update session_v2 set time_busy = null, time_idle = null,"
                        " time_created = ? where id = 'ses_ui'", ((61 * 60 - 60) * 1000,))
        self.db.commit()
        out = self.nudge(61)
        self.assertEqual([sid for sid, _ in self.sent], ["ses_ui"])
        self.assertIn("woke ses_ui for M-1", self.wakes_log())

    def test_relevo_con_pendientes_corre_el_wake(self):
        # RELEVO-SIN-WAKE: el relevo termina corriendo el wake del buzón si tiene no leídos.
        from unittest.mock import patch
        self.session("ses_vieja", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        self.session("ses_nueva", f"inbox.py read {self.root} PM-ui", 2, to="PM-ui")
        wake.pm_sessions.save(self.root, {**wake.pm_sessions.registry(self.root),
                                          "PM-ui": {"id": "ses_vieja"}})
        for i in range(3):
            inbox.send(self.root, "PM-ui", "PO", "[aviso] " + (f"pendiente {i}"))
        with patch.object(wake.pm_sessions, "api", return_value=[]), \
             patch.object(wake, "send_prompt", lambda sid, text: self.sent.append((sid, text))):
            self.assertEqual(wake.manage_pm([self.root, "PM-ui", "--adoptar", "ses_nueva",
                                             "--reemplazar", "ses_vieja"]), 0)
        self.assertEqual(wake.pm_sessions.registry(self.root)["PM-ui"]["id"], "ses_nueva")
        self.assertEqual([sid for sid, _ in self.sent], ["ses_nueva"])
        self.assertIn("M-1", self.sent[0][1])
        with open(wake_nucleo.log_path(self.root), encoding="utf-8") as f:
            self.assertTrue(any("woke ses_nueva for M-1 M-2 M-3" in line for line in f))

    def test_alta_sin_pendientes_no_corre_wake(self):
        # Sin no leídos no hay wake.
        from unittest.mock import patch
        self.session("ses_nueva", f"inbox.py read {self.root} PM-ui", 1, to="PM-ui")
        wake.pm_sessions.save(self.root, {})
        with patch.object(wake, "run") as mock_run:
            self.assertEqual(wake.manage_pm([self.root, "PM-ui", "--adoptar", "ses_nueva"]), 0)
        mock_run.assert_not_called()


@salta_en_rapido
class RepoTest(unittest.TestCase):
    """The CLI takes the repo and finds the mailbox; the repo of a moved mailbox is still the repo."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(os.path.join(self.repo, "gestion", "inbox"))

    def tearDown(self):
        self.tmp.cleanup()

    def test_mailbox_and_repo_follow_scrum_toml(self):
        # 2026-11-05: ORDEN-4 movió inbox/ a gestion/ y el barrido de launchd, con la ruta vieja,
        # recreó inbox/ en la raíz: nadie despertó y sus alarmas no las leyó nadie.
        with open(os.path.join(self.repo, ".scrum.toml"), "w") as f:
            f.write('gestion = "gestion"\n')
        box = os.path.join(self.repo, "gestion", "inbox")
        self.assertEqual(wake_nucleo.mailbox_root(self.repo), box)
        self.assertEqual(wake_nucleo.mailbox_root(box), box)        # a mailbox path still works
        with self.assertRaises(SystemExit):
            wake_nucleo.repo_arg(box)                                # --sweep/--reap: only the repo
        self.assertEqual(wake_nucleo.repo_arg(self.repo), self.repo)

    def test_activos_counts_only_recent_sessions_of_the_repo(self):
        db_path = os.path.join(self.tmp.name, "oc.db")
        db = sqlite3.connect(db_path)
        db.execute("create table session_v2 (id text, title text, directory text, time_updated int,"
                   " time_busy int, time_idle int)")
        at = 1_000_000.0
        rows = [("s1", "dev en subcarpeta", os.path.join(self.repo, "gestion"), at - 60, 2, 1),
                ("s2", "PO", self.repo, at - 300, 1, 2),
                ("s3", "viejo", self.repo, at - 3600, 1, 2),
                ("s4", "otro proyecto", self.repo + "-otro", at - 10, 1, 2)]
        db.executemany("insert into session_v2 values (?,?,?,?,?,?)",
                       [(i, t, d, u * 1000, b, idle) for i, t, d, u, b, idle in rows])
        db.commit()
        db.close()
        lines = wake.activos(self.repo, 10, db_path=db_path, at=at)
        self.assertEqual([l.split()[-1] for l in lines], ["s1", "s2"])
        self.assertIn("busy", lines[0])
        self.assertIn("idle", lines[1])
        # 2026-11-05 13:06: the PO passed the gestion repo and read «nadie» as «the dev is idle».
        # A path where no session ever ran is an error, never an empty answer.
        with self.assertRaises(SystemExit):
            wake.activos(self.repo + "-gestion", 10, db_path=db_path, at=at)
        self.assertEqual(wake.activos(self.repo, 0.01, db_path=db_path, at=at), [])  # nobody now: ok


class ReapJobTest(unittest.TestCase):
    """EJEC-0G: --reap no avisa con un job en segundo plano pendiente; con el job colgado
    más allá del tope sí (con el motivo en el aviso); el dev terminado de verdad avisa igual."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        self._db_antes = wake.DB
        wake.DB = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(wake.DB)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
            " time_busy int, time_idle int, time_created int, title text);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        self.now = int(time.time() * 1000)

    def tearDown(self):
        self.db.close()
        wake.DB = self._db_antes
        self.tmp.cleanup()

    def dev(self, sid, idle_ms_ago=30_000, outcome="succeeded", pm="PM-ejecutable", ticket="EJEC-0G"):
        self.db.execute("insert into session_v2 (id, parent_id, directory, time_archived,"
                        " time_busy, time_idle, time_created, title) values (?,?,?,null,?,?,?,?)",
                        (sid, "ses_pm", self.project, 1, self.now - idle_ms_ago,
                         self.now, f"dev {ticket}"))
        self.db.execute("insert into session_message values (?,'user',?,?)",
                        (sid, self.now - 3_600_000, json.dumps({"text": f"TO: dev {ticket}. Haz el fix."})))
        self.db.execute("insert into session_message values (?,'idle',?,?)",
                        (sid, self.now - idle_ms_ago, json.dumps({"outcome": outcome})))
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": pm}) + "\n")
        self.db.commit()

    def launch(self, sid, job, ms_ago):
        tool = {"type": "tool", "name": "shell",
                "state": {"status": "running",
                          "input": {"command": "python3 -m unittest discover -s scripts/tests"},
                          "metadata": {"shellID": job, "pid": 123},
                          "content": [{"type": "text",
                                       "text": f"Command moved to the background (shell ID: {job})."}]}}
        self.db.execute("insert into session_message values (?,'assistant',?,?)",
                        (sid, self.now - ms_ago, json.dumps({"content": [tool]})))
        self.db.commit()

    def close(self, sid, job, ms_ago, state="completed"):
        self.db.execute("insert into session_message values (?,'synthetic',?,?)",
                        (sid, self.now - ms_ago,
                         json.dumps({"metadata": {"source": "shell", "shellID": job, "jobID": job,
                                                  "state": state}})))
        self.db.commit()

    def avisos(self, pm="PM-ejecutable"):
        return [m.text for m in inbox.messages(self.root, pm)]

    def marcado(self):
        try:
            with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), encoding="utf-8") as f:
                return {line.strip() for line in f if line.strip()}
        except FileNotFoundError:
            return set()

    def reap(self):
        # db_path se liga en el def de detectar_terminados a la base real: pasar la del test.
        # Ruta común: el sweep como respaldo corre el mismo paso del núcleo que el --reap.
        return wake.detectar_terminados(self.project, wake.DB)

    def test_job_pendiente_fresco_no_avisa_ni_marca(self):
        self.dev("ses_dev")
        self.launch("ses_dev", "sh_aaa", 60_000)
        self.assertEqual(self.reap(), [])
        self.assertEqual(self.avisos(), [])
        self.assertNotIn("ses_dev", self.marcado())

    def test_job_cerrado_si_avisa(self):
        self.dev("ses_dev")
        self.launch("ses_dev", "sh_aaa", 120_000)
        self.close("ses_dev", "sh_aaa", 60_000)
        self.assertEqual(len(self.reap()), 1)
        self.assertIn("EJEC-0G terminó sin entregar", self.avisos()[0])
        self.assertNotIn("colgado", self.avisos()[0])

    def test_job_colgado_mas_alla_del_tope_si_avisa_con_motivo(self):
        self.dev("ses_dev")
        self.launch("ses_dev", "sh_aaa", 31 * 60_000)
        self.assertEqual(len(self.reap()), 1)
        self.assertIn("sh_aaa", self.avisos()[0])
        self.assertIn("colgado", self.avisos()[0])

    def test_dev_terminado_de_verdad_sigue_avisando(self):
        self.dev("ses_dev")
        self.assertEqual(len(self.reap()), 1)
        self.assertIn("EJEC-0G terminó sin entregar", self.avisos()[0])

    def test_reap_filtra_ventana_y_registro_antes_de_consultar_outcome(self):
        self.dev("ses_reciente")
        self.dev("ses_vieja", idle_ms_ago=31 * 60_000)
        # Sesión reciente de otro repo: existe en SQLite, pero no en el log de este inbox.
        self.db.execute("insert into session_v2 values ('ses_otro_repo','ses_pm','/otro',null,1,?,?,'dev EJEC-0G')",
                        (self.now - 30_000, self.now))
        self.db.execute("insert into session_message values ('ses_otro_repo','idle',?,?)",
                        (self.now - 30_000, json.dumps({"outcome": "succeeded"})))
        self.db.commit()

        # Filtros del adapter antes de consultar evidencia por sesion: la ruta
        # comun solo trae metadata y registro; el espionaje cae en el punto de
        # consulta por sesion del adapter (trabajo pendiente por sid).
        puerto_mod = wake._puerto_mod()
        with mock.patch.object(puerto_mod.Opencode, "trabajo_pendiente",
                               wraps=puerto_mod.Opencode.trabajo_pendiente) as pendiente:
            self.assertEqual(len(self.reap()), 1)
            consultados = [call.args[0] for call in pendiente.call_args_list]
            # Solo la reciente: vieja y ajena se filtran por ventana y registro
            # antes de consultar historial. El núcleo la vuelve a leer para el
            # motivo colgado del aviso.
            self.assertEqual(set(consultados), {"ses_reciente"}, consultados)
        self.assertIn("EJEC-0G terminó sin entregar", self.avisos()[0])

    def test_reap_sin_registro_no_consulta_outcome_ni_adivina_pertenencia(self):
        self.db.execute("insert into session_v2 values ('ses_sin_registro','ses_pm',?,null,1,?,?,'dev EJEC-0G')",
                        (self.project, self.now - 30_000, self.now))
        self.db.execute("insert into session_message values ('ses_sin_registro','idle',?,?)",
                        (self.now - 30_000, json.dumps({"outcome": "succeeded"})))
        self.db.commit()

        puerto_mod = wake._puerto_mod()
        with mock.patch.object(puerto_mod.Opencode, "trabajo_pendiente",
                               wraps=puerto_mod.Opencode.trabajo_pendiente) as pendiente:
            self.assertEqual(self.reap(), [])
            pendiente.assert_not_called()
        self.assertEqual(self.avisos(), [])

    def test_reap_repetido_no_duplica_aviso(self):
        self.dev("ses_dev")
        self.assertEqual(len(self.reap()), 1)
        self.assertEqual(self.reap(), [])
        self.assertEqual(len(self.avisos()), 1)


class BarridoCheckTest(unittest.TestCase):
    """BARRIDO-SIN-CHECK: el barrido del núcleo corre el check por cadencia y sigue si falla."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(os.path.join(self.repo, "gestion", "inbox"))
        with open(os.path.join(self.repo, ".scrum.toml"), "w") as f:
            f.write('gestion = "gestion"\n')
        self.root = wake_nucleo.mailbox_root(self.repo)

    def tearDown(self):
        self.tmp.cleanup()

    def _barrido_sin_harness(self):
        """Dobles del núcleo: ningún adapter interviene en esta prueba del check."""
        return (
            mock.patch.object(barrido.harness, "cargar",
                              return_value=types.SimpleNamespace(crear=lambda _r: object())),
            mock.patch.object(barrido.despertar, "despertar", return_value=(0, None)),
            mock.patch.object(barrido.vigilar, "ciclo"),
        )

    def test_barrido_corre_el_check_en_cada_pasada_sin_duplicar(self):
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w") as f:
            json.dump({"corte_arranque": "2026-11-19 00:00 -0300"}, f)
        inbox.send(self.root, "PO", "PM-ui", "[bloqueo] Falta la base",
                   "2026-11-19 01:00 -0300")
        ahora = datetime.datetime.fromisoformat("2026-11-19T03:00:00-03:00")
        diagnostico = partial(inbox.diagnostico, today=ahora,
                              db_path=os.path.join(self.tmp.name, "absent.db"))
        with (mock.patch.object(inbox, "diagnostico", side_effect=diagnostico),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.despertar, "despertar", return_value=(0, None)),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[])):
            for _ in range(2):
                # Cada pasada es una cadencia distinta: la marca la pone
                # `barrido.check_y_archivar`, se retira para simular el ciclo.
                marca = os.path.join(self.root, barrido.BARRIDO_MARCA)
                if os.path.exists(marca):
                    os.remove(marca)
                with redirect_stdout(io.StringIO()) as salida:
                    self.assertEqual(barrido.main([self.repo]), 0)
                self.assertIn("FLAG PO: M-1 from PM-ui unread for", salida.getvalue())
                self.assertEqual([m.sender for m in inbox.messages(self.root, "claude")],
                                 ["check"])

    def test_barrido_sigue_si_el_check_falla(self):
        with (mock.patch.object(inbox, "diagnostico", side_effect=OSError("check roto")),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.despertar, "despertar", return_value=(0, None)),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[]) as archivo,
              redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()) as errores):
            self.assertEqual(barrido.main([self.repo]), 0)
        self.assertIn("check roto", errores.getvalue())
        # Antes se comprobaba `wake.sweep`/`wake.reap`; con el barrido en el
        # núcleo la aserción equivalente es que el archivo sí corrió.
        # PODA-LANZAR (dueño 2026-11-26): citado 1:1 —
        #   archivo.assert_called_once_with(self.repo, tables=False)
        archivo.assert_called_once_with(self.repo, tables=True)


class BarridoInstaladoTest(unittest.TestCase):
    """FONDO-UNICO fase 1: un job por máquina; la plantilla vive en `proyectos`."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        self.casa = os.path.join(self.tmp.name, "casa")
        os.makedirs(self.casa)
        self._viejo = os.environ.get("AGENT_RELAY_DIR")
        os.environ["AGENT_RELAY_DIR"] = os.path.join(self.casa, ".agent-relay")

    def tearDown(self):
        if self._viejo is None:
            os.environ.pop("AGENT_RELAY_DIR", None)
        else:
            os.environ["AGENT_RELAY_DIR"] = self._viejo
        self.tmp.cleanup()

    def test_plist_igual_forma_que_el_job_operativo(self):
        texto = proyectos.texto_plist_fondo(python="/opt/homebrew/bin/python3",
                                          casa=self.casa)
        datos = plistlib.loads(texto.encode("utf-8"))
        self.assertEqual(datos["Label"], proyectos.ETIQUETA_FONDO)
        self.assertEqual(datos["StartInterval"], umbrales.barrido_intervalo_s)
        self.assertEqual(datos["ProgramArguments"],
                         ["/opt/homebrew/bin/python3",
                          os.path.abspath(os.path.join(os.path.dirname(__file__),
                                                       "../../scripts/barrido.py")),
                          "--fondo"])
        self.assertTrue(datos["RunAtLoad"])
        self.assertNotIn("adapters/", texto)

    def test_plist_usa_la_casa_actual_sin_rutas_fijas(self):
        with mock.patch.object(proyectos, "path_launchd", return_value="/usr/bin:/bin"):
            texto = proyectos.texto_plist_fondo(python="/opt/homebrew/bin/python3",
                                              casa="/home/otra")
        datos = plistlib.loads(texto.encode("utf-8"))
        hogar = os.path.expanduser("~")
        for clave in ("StandardOutPath", "StandardErrorPath", "WorkingDirectory"):
            self.assertNotIn(hogar, datos[clave], clave)
        self.assertNotIn(".opencode/bin", datos["EnvironmentVariables"]["PATH"])
        self.assertEqual(datos["StandardOutPath"],
                         "/home/otra/Library/Logs/relay-fondo.log")
        self.assertEqual(datos["StandardErrorPath"],
                         "/home/otra/Library/Logs/relay-fondo.log")

    def test_plist_por_defecto_usa_la_casa_actual(self):
        texto = proyectos.texto_plist_fondo(python="/opt/homebrew/bin/python3")
        self.assertIn(os.path.expanduser("~"), texto)

    def test_instala_escribe_y_carga_con_dobles(self):
        agentes = os.path.join(self.tmp.name, "LaunchAgents")
        llamadas = []
        destino = puerto_opencode.instala_barrido(self.repo, agentes=agentes,
                                       ejecuta=llamadas.append)
        self.assertEqual(destino,
                         os.path.join(agentes, "cl.jitdata.relay.fondo.plist"))
        with open(destino, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("--fondo", texto)
        self.assertIn("cl.jitdata.relay.fondo", texto)
        import proyectos as _p
        self.assertIn(os.path.realpath(self.repo), _p.leer())
        self.assertEqual(llamadas, [["launchctl", "unload", "-w", destino],
                                   ["launchctl", "load", "-w", destino]])

    def test_instala_dos_veces_sin_fallar(self):
        agentes = os.path.join(self.tmp.name, "LaunchAgents")
        llamadas = []
        primero = puerto_opencode.instala_barrido(self.repo, agentes=agentes,
                                       ejecuta=llamadas.append)
        segundo = puerto_opencode.instala_barrido(self.repo, agentes=agentes,
                                       ejecuta=llamadas.append)
        self.assertEqual(primero, segundo)
        self.assertEqual(llamadas,
                         [["launchctl", "unload", "-w", primero],
                          ["launchctl", "load", "-w", primero]] * 2)

    def test_instala_tolera_descarga_de_job_no_cargado(self):
        agentes = os.path.join(self.tmp.name, "LaunchAgents")
        llamadas = []

        def ejecuta(argv):
            llamadas.append(argv)
            if argv[1] == "unload":
                raise OSError("job no cargado")

        destino = puerto_opencode.instala_barrido(self.repo, agentes=agentes,
                                       ejecuta=ejecuta)
        self.assertEqual(llamadas, [["launchctl", "unload", "-w", destino],
                                    ["launchctl", "load", "-w", destino]])

    def test_instala_barrido_cli_deja_el_job(self):
        with mock.patch.object(puerto_opencode, "instala_barrido",
                               return_value="/tmp/job.plist") as instala:
            with redirect_stdout(io.StringIO()) as salida:
                self.assertEqual(wake.main(["--instala-barrido", self.repo]), 0)
        instala.assert_called_once_with(self.repo)
        self.assertIn("/tmp/job.plist", salida.getvalue())


class BarridoEnCheckTest(unittest.TestCase):
    """EJEC-P3: `check`/`lanzar` disparan el barrido del núcleo, sin segundo despacho."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(os.path.join(self.repo, "gestion", "inbox", ".lanzar"))
        with open(os.path.join(self.repo, ".scrum.toml"), "w") as f:
            f.write('gestion = "gestion"\n')
        with open(os.path.join(self.repo, "gestion", "inbox", ".lanzar", "log"), "w") as f:
            f.write(json.dumps({"project": self.repo}) + "\n")
        self.root = wake_nucleo.mailbox_root(self.repo)

    def tearDown(self):
        self.tmp.cleanup()

    def _assert_despecho(self, disparo):
        disparo.assert_called_once()
        argv = disparo.call_args.args[0]
        self.assertEqual(os.path.basename(argv[1]), "barrido.py")
        self.assertEqual(argv[-2:], ["--kick", self.root])

    def test_check_dispara_el_barrido_sin_programador_de_tareas(self):
        """El barrido agnóstico se desprende desde el propio `check`."""
        with (mock.patch.object(inbox, "diagnostico", return_value=([], [])),
              mock.patch.object(inbox.subprocess, "Popen") as disparo,
              redirect_stdout(io.StringIO())):
            self.assertEqual(inbox.main(["check", self.root]), 0)
        self._assert_despecho(disparo)

    def test_check_con_sin_barrido_no_dispara_la_pasada(self):
        """`--sin-barrido` evita que el check vuelva a desprender la pasada en curso."""
        with (mock.patch.object(inbox, "_kick",
                                side_effect=AssertionError("doble despacho")),
              mock.patch.object(inbox, "diagnostico", return_value=([], [])),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.despertar, "despertar", return_value=(0, None)),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[]),
              redirect_stdout(io.StringIO())):
            self.assertEqual(barrido.main([self.repo]), 0)

    def test_lanzar_tambien_dispara_el_barrido(self):
        prompt = os.path.join(self.tmp.name, "prompt.md")
        with open(prompt, "w", encoding="utf-8") as f:
            f.write("TO: dev-T-1\nHaz el fix.\n")
        with (mock.patch("dev_worktree.pm_line", return_value=None),
              mock.patch.object(inbox, "_kick") as kick,
              redirect_stdout(io.StringIO())):
            rc = inbox.main(["lanzar", self.root, "--pm", "PM-ui", "--ticket", "T-1",
                             "--prompt", prompt, "--repo", self.repo])
        self.assertEqual(rc, 0)
        kick.assert_called_once_with(self.root)

    def test_sin_lider_no_hace_segundo_despacho(self):
        """Si el barrido del servicio ya corre (líder vivo), el kick no corre otra pasada."""
        with (mock.patch.object(barrido_lider, "soy_lider", return_value=False),
              mock.patch.object(barrido, "barrer",
                                side_effect=AssertionError("segundo despacho"))):
            self.assertEqual(barrido.kick(self.root), ["no es líder, se omite este barrido"])

    def test_una_sola_pasada_por_cadencia(self):
        """Dos kicks seguidos corren una sola pasada: la cadencia la impone `check_y_archivar`."""
        with (mock.patch.object(barrido_lider, "soy_lider", return_value=True),
              mock.patch.object(inbox, "diagnostico", return_value=([], [])),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.despertar, "despertar", return_value=(0, None)),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[]) as archivo,
              redirect_stdout(io.StringIO())):
            barrido.kick(self.root)
            barrido.kick(self.root)
        # PODA-LANZAR (dueño 2026-11-26): citado 1:1 —
        #   archivo.assert_called_once_with(self.repo, tables=False)
        archivo.assert_called_once_with(self.repo, tables=True)

    def test_sweep_reciente_omite_el_kick_sin_segundo_despacho(self):
        """Una pasada reciente deja la marca y el kick posterior no despacha otra."""
        with (mock.patch.object(barrido_lider, "soy_lider", return_value=True),
              mock.patch.object(inbox, "diagnostico", return_value=([], [])),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.despertar, "despertar", return_value=(0, None)),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[]) as archivo,
              redirect_stdout(io.StringIO())):
            self.assertEqual(barrido.main([self.repo]), 0)
            self.assertEqual(barrido.kick(self.root),
                             ["barrido reciente, se omite este"])
        # PODA-LANZAR (dueño 2026-11-26): citado 1:1 —
        #   archivo.assert_called_once_with(self.repo, tables=False)
        archivo.assert_called_once_with(self.repo, tables=True)


if __name__ == "__main__":
    unittest.main()
