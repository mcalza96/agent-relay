"""Candados del borrado de sesiones en el reap (wake.reap_borrados).

Base sqlite de prueba y `opencode` simulado (runner): nada toca la base real.
"""
import json
import os
import sqlite3
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import inbox  # noqa: E402
import wake  # noqa: E402


class BorradosTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root, exist_ok=True)
        # El checkout principal: las sesiones de PO/PM solo valen ahí (pm_sessions.home).
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        self.db_path = os.path.join(self.tmp.name, "opencode.db")
        wake.DB = self.db_path
        self.db = sqlite3.connect(self.db_path)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        self.db.commit()
        self.borrados = []

    def tearDown(self):
        try:
            self.db.close()
        except Exception:
            pass
        self.tmp.cleanup()

    # -- ayudas -----------------------------------------------------------
    def pm_session(self, sid, box, t, to=None, busy=False, reads=1):
        self.db.execute(
            "insert into session_v2 values (?,?,?,?,?,?,?,?)",
            (sid, None, box, self.project, None, 2 if busy else 1, 1 if busy else 2, t))
        if to:
            self.db.execute("insert into session_message values (?,?,?,?)",
                            (sid, "user", t - 0.5, json.dumps({"text": f"TO: {to}"})))
        for i in range(reads):
            tool = {"type": "tool", "state": {"input": {"command": f"inbox.py read {self.root} {box}"},
                                              "content": [{"type": "text", "text": "ok"}]}}
            self.db.execute("insert into session_message values (?,?,?,?)",
                            (sid, "assistant", t + i, json.dumps({"content": [tool]})))
        self.db.commit()
        if to == box:
            self.register(box, sid)

    def register(self, box, sid):
        wake.pm_sessions.save(self.root, {**wake.pm_sessions.registry(self.root), box: {"id": sid}})

    def dev_session(self, sid, parent, t, busy=False, ticket="CAL-1"):
        self.db.execute(
            "insert into session_v2 values (?,?,?,?,?,?,?,?)",
            (sid, parent, f"dev {ticket}", self.project, None, 2 if busy else 1, 1 if busy else 2, t))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        (sid, "user", t - 0.5, json.dumps({"text": f"TO: dev {ticket}"})))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        (sid, "idle", t, json.dumps({"outcome": "succeeded"})))
        self.db.commit()

    def aviso(self, *sids):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", ".aviso-dev"), "a", encoding="utf-8") as f:
            for sid in sids:
                f.write(sid + "\n")

    def lanzar_log(self, *entries):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            for sid, pm in entries:
                f.write(json.dumps({"session": sid, "pm": pm, "ticket": "CAL-1", "id": sid}) + "\n")

    def buzon(self, *boxes):
        for box in boxes:
            inbox.send(self.root, box, "PO", '[aviso] hola')

    def borrados_de(self, **kw):
        kw.setdefault("delete", self.borrados.append)
        return wake.reap_borrados(self.project, db_path=self.db_path, **kw)

    # -- devs -------------------------------------------------------------
    def test_dev_procesado_se_borra_sin_procesar_y_busy_no(self):
        self.buzon("PM-a")
        self.pm_session("ses_pm", "PM-a", 1, to="PM-a")
        self.dev_session("ses_ok", "ses_pm", 2)                    # procesado e idle: se borra
        self.dev_session("ses_falta", "ses_pm", 3)                # sin procesar: no
        self.dev_session("ses_busy", "ses_pm", 4, busy=True)      # busy: no
        self.dev_session("ses_huerfano", None, 5)                 # sin parent ni log: no
        self.lanzar_log(("ses_ok", "PM-a"), ("ses_falta", "PM-a"),
                        ("ses_busy", "PM-a"))
        self.aviso("ses_ok", "ses_busy", "ses_huerfano")
        self.borrados_de()
        self.assertEqual(self.borrados, ["ses_ok"])

    def test_dev_sin_parent_pero_lanzado_se_borra(self):
        self.buzon("PM-a")
        self.pm_session("ses_pm", "PM-a", 1, to="PM-a")
        self.dev_session("ses_top", None, 2)  # lanzado por lanzar.py, sin parent_id
        self.lanzar_log(("ses_top", "PM-a"))
        self.aviso("ses_top")
        self.borrados_de()
        self.assertEqual(self.borrados, ["ses_top"])

    # -- PM reemplazado ----------------------------------------------------
    def test_vieja_se_borra_vigente_no(self):
        self.buzon("PM-a")
        self.pm_session("ses_vieja", "PM-a", 1, to="PM-a")
        self.pm_session("ses_nueva", "PM-a", 2, to="PM-a")
        lines = self.borrados_de()
        self.assertEqual(self.borrados, ["ses_vieja"])
        self.assertTrue(any("PM reemplazado por ses_nueva" in l for l in lines))
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            log = f.read()
        self.assertIn("ses_vieja", log)
        self.assertIn("PM reemplazado por ses_nueva", log)

    def test_po_que_revisa_no_se_borra(self):
        self.buzon("PM-a")
        self.pm_session("ses_pm", "PM-a", 1, to="PM-a")
        self.pm_session("ses_po", "PM-a", 2, to="PO")
        tool = {"type": "tool", "state": {"input": {"command": "inbox.py send --to PM-a --from PO 'rev'"}}}
        self.db.execute("insert into session_message values ('ses_po','assistant',3,?)",
                        (json.dumps({"content": [tool]}),))
        self.db.commit()
        self.borrados_de()
        self.assertEqual(self.borrados, [])

    def test_lectora_de_dos_buzones_se_borra_una_vez(self):
        self.buzon("PM-a", "PM-b")
        self.pm_session("ses_x", "PM-a", 1)
        tool = {"type": "tool", "state": {"input": {
            "command": f"inbox.py read {self.root} PM-b"}}}
        self.db.execute("insert into session_message values (?,?,?,?)",
                        ("ses_x", "assistant", 2, json.dumps({"content": [tool]})))
        self.pm_session("ses_a", "PM-a", 3, to="PM-a")
        self.pm_session("ses_b", "PM-b", 4, to="PM-b")
        self.borrados_de()
        self.assertEqual(self.borrados, ["ses_x"])

    def test_vieja_con_hijo_sin_procesar_no_se_borra(self):
        self.buzon("PM-a")
        self.pm_session("ses_vieja", "PM-a", 1, to="PM-a")
        self.pm_session("ses_nueva", "PM-a", 2, to="PM-a")
        self.dev_session("ses_hijo", "ses_vieja", 3)
        self.borrados_de()
        self.assertEqual(self.borrados, [])  # hijo sin procesar: bloquea
        self.aviso("ses_hijo")
        self.borrados_de()
        # procesado: ya no bloquea, y el hijo procesado también se va
        self.assertEqual(self.borrados, ["ses_hijo", "ses_vieja"])

    def test_vieja_que_es_vigente_de_otro_buzon_no_se_borra(self):
        self.buzon("PM-a", "PM-b")
        self.pm_session("ses_vieja", "PM-a", 1)  # sin TO: lee ambos buzones
        self.db.execute("insert into session_message values ('ses_vieja','assistant',1.5,?)",
                        (json.dumps({"content": [{"type": "tool", "state": {
                            "input": {"command": f"inbox.py read {self.root} PM-b"}}}]}),))
        self.db.commit()
        self.pm_session("ses_nueva", "PM-a", 2, to="PM-a")
        self.register("PM-b", "ses_vieja")
        self.assertEqual(wake.find_session(self.db, self.root, "PM-b"), "ses_vieja")
        self.borrados_de()
        self.assertEqual(self.borrados, [])

    # -- inactividad (dueño 2026-11-11: no borrar sesiones con trabajo actual) --
    def test_reemplazada_reciente_no_se_borra_antigua_si(self):
        self.buzon("PM-a")
        ahora = int(time.time() * 1000)
        self.pm_session("ses_vieja", "PM-a", ahora - 10 * 60 * 1000, to="PM-a")
        self.pm_session("ses_nueva", "PM-a", ahora - 5 * 60 * 1000, to="PM-a")
        self.borrados_de()
        self.assertEqual(self.borrados, [])  # mensaje hace 10 min: no se toca
        self.db.execute("update session_message set time_created = ? where session_id = 'ses_vieja'",
                        (ahora - 120 * 60 * 1000,))
        self.db.commit()
        self.borrados_de()
        self.assertEqual(self.borrados, ["ses_vieja"])  # con 2 h quieta: se borra

    def test_dev_procesado_con_actividad_reciente_no_se_borra(self):
        self.buzon("PM-a")
        ahora = int(time.time() * 1000)
        viejo = ahora - 180 * 60 * 1000
        self.pm_session("ses_pm", "PM-a", viejo, to="PM-a")
        self.dev_session("ses_dev", "ses_pm", viejo)
        self.db.execute("insert into session_message values ('ses_dev','assistant',?,?)",
                        (ahora - 10 * 60 * 1000,
                         json.dumps({"content": [{"type": "tool", "state": {
                             "input": {"command": "git status"},
                             "content": [{"type": "text", "text": "ok"}]}}]})))
        self.db.commit()
        self.lanzar_log(("ses_dev", "PM-a"))
        self.aviso("ses_dev")
        self.borrados_de()
        self.assertEqual(self.borrados, [])  # procesado pero activo hace 10 min: no
        self.db.execute("update session_message set time_created = ? where session_id = 'ses_dev'",
                        (ahora - 120 * 60 * 1000,))
        self.db.commit()
        self.borrados_de()
        self.assertEqual(self.borrados, ["ses_dev"])  # con 2 h quieto: se borra

    def test_pm_reemplazado_con_hijo_activo_no_se_borra(self):
        self.buzon("PM-a")
        ahora = int(time.time() * 1000)
        viejo = ahora - 180 * 60 * 1000
        self.pm_session("ses_vieja", "PM-a", viejo, to="PM-a")
        self.pm_session("ses_nueva", "PM-a", viejo + 1, to="PM-a")
        self.dev_session("ses_hijo", "ses_vieja", viejo)
        self.db.execute("insert into session_message values ('ses_hijo','assistant',?,?)",
                        (ahora - 10 * 60 * 1000,
                         json.dumps({"content": [{"type": "tool", "state": {
                             "input": {"command": "git status"},
                             "content": [{"type": "text", "text": "ok"}]}}]})))
        self.db.commit()
        self.aviso("ses_hijo")  # procesado igual: la actividad del hijo protege al padre
        self.borrados_de()
        self.assertEqual(self.borrados, [])

    # -- la vigente del PO nunca entra en la lista ---------------------------
    def test_po_vigente_sin_firma_tampoco_se_borra(self):
        # La sesión registrada para PO también leyó PM-a. El reap debe conservarla.
        self.buzon("PO", "PM-a")
        self.pm_session("ses_x", "PM-a", 1)  # sin TO: pasa el filtro de identidad
        self.db.execute("insert into session_message values ('ses_x','assistant',2,?)",
                        (json.dumps({"content": [{"type": "tool", "state": {
                            "input": {"command": f"inbox.py read {self.root} PO"}}}]}),))
        self.pm_session("ses_pm", "PM-a", 3, to="PM-a")
        self.pm_session("ses_po", "PO", 0.5, to="PO")
        self.db.commit()
        self.register("PO", "ses_x")
        self.assertEqual(wake.find_session(self.db, self.root, "PO"), "ses_x")
        self.borrados_de()
        self.assertNotIn("ses_x", self.borrados)
        self.assertEqual(self.borrados, ["ses_po"])  # la reemplazada del PO sí se va

    # -- modo y fallos ------------------------------------------------------
    def test_barrido_unico_da_lo_mismo_que_un_like_por_buzon(self):
        self.buzon("PM-a")
        self.pm_session("ses_vieja", "PM-a", 1, to="PM-a")
        self.pm_session("ses_nueva", "PM-a", 2, to="PM-a")
        rows = wake._read_rows(self.db)
        self.assertEqual(wake.find_all_sessions(self.db, self.root, "PM-a"),
                         wake.find_all_sessions(self.db, self.root, "PM-a", _rows=rows, _ident={}))
    def test_en_seco_no_borra(self):
        self.buzon("PM-a")
        self.pm_session("ses_vieja", "PM-a", 1, to="PM-a")
        self.pm_session("ses_nueva", "PM-a", 2, to="PM-a")

        def boom(sid):
            raise AssertionError(f"no debió borrar {sid}")

        lines = wake.reap_borrados(self.project, db_path=self.db_path, en_seco=True, delete=boom)
        self.assertTrue(any("borraría" in l and "ses_vieja" in l for l in lines))
        self.assertFalse(os.path.exists(os.path.join(self.root, ".wakes.log")))

    def test_otro_borrado_en_curso_se_omite(self):
        import fcntl
        self.buzon("PM-a")
        self.pm_session("ses_vieja", "PM-a", 1, to="PM-a")
        self.pm_session("ses_nueva", "PM-a", 2, to="PM-a")
        with open(os.path.join(self.root, ".borrados.lock"), "w") as tomado:
            fcntl.flock(tomado, fcntl.LOCK_EX)
            lines = self.borrados_de()
        self.assertEqual(self.borrados, [])
        self.assertTrue(any("otro borrado en curso" in l for l in lines))

    def test_fallo_se_registra_y_el_reap_sigue(self):
        self.buzon("PM-a")
        # ses_pm existe solo para resolver el PM del dev (sin lectura: no compite por el buzón)
        self.db.execute("insert into session_v2 values ('ses_pm',null,'PM-a',?,null,1,2,1)",
                        (self.project,))
        self.db.execute("insert into session_message values ('ses_pm','user',0,?)",
                        (json.dumps({"text": "TO: PM-a"}),))
        self.pm_session("ses_vieja", "PM-a", 1)
        self.pm_session("ses_nueva", "PM-a", 2, to="PM-a")
        self.dev_session("ses_ok", "ses_pm", 3)
        self.lanzar_log(("ses_ok", "PM-a"))
        self.aviso("ses_ok")
        self.db.commit()

        def falla_o_guarda(sid):
            if sid == "ses_ok":
                raise RuntimeError("permiso denegado")
            self.borrados.append(sid)

        lines = wake.reap_borrados(self.project, db_path=self.db_path, delete=falla_o_guarda)
        self.assertEqual(self.borrados, ["ses_vieja"])
        self.assertTrue(any("falló ses_ok" in l or "borrado falló ses_ok" in l for l in lines))
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            log = f.read()
        self.assertIn("borrado falló ses_ok", log)
        self.assertIn("ses_vieja", log)


if __name__ == "__main__":
    unittest.main()
