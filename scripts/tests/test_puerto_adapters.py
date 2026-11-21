"""Contrato por adapter con dobles (paso 3 WAKE-PUERTO).

Cada adapter real (`adapters/<nombre>/harness.py`) cumple el contrato con
sus dobles: nada toca el CLI real ni genera procesos (protocolo M-49). La
bateria comun parametrizada vive en `test_harness_contrato.py`; aqui los
detalles propios de cada harness (sesiones, estado, ultimo turno,
interrumpir, preguntas, archivar, borrar) y lo no declarado.
"""
import importlib.util
import json
import os
import sqlite3
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
sys.path.insert(0, SCRIPTS)
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402


def _cargar(nombre, harness):
    spec = importlib.util.spec_from_file_location(
        f"puerto_{nombre}_test", os.path.join(ADAPTERS, harness, "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[f"puerto_{nombre}_test"] = mod
    spec.loader.exec_module(mod)
    return mod


class OpencodePuertoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        pm_sessions.save(self.root, {"PM-x": {"harness": "opencode", "id": "ses_pm"}})
        self.db_path = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(self.db_path)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int,"
            " time_updated int, data text);")
        ahora = 1795217600000
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                        ("ses_pm", None, "PM-x", self.project, None, 1, 2, ahora))
        self.db.execute("insert into session_message values (?,?,?,?,?)",
                        ("ses_pm", "user", ahora, ahora, json.dumps({"text": "TO: PM-x"})))
        self.db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                        ("ses_dev", "ses_pm", "dev T-5", self.project, None, ahora, ahora - 1, ahora))
        self.db.execute("insert into session_message values (?,?,?,?,?)",
                        ("ses_dev", "user", ahora - 1000, ahora - 1000,
                         json.dumps({"text": "TO: dev T-5. Haz el fix."})))
        content = [{"type": "tool", "tool": "Bash",
                    "state": {"status": "running", "input": {"command": "sleep 60"}}}]
        self.db.execute("insert into session_message values (?,?,?,?,?)",
                        ("ses_dev", "assistant", ahora, ahora, json.dumps({"content": content})))
        self.db.commit()
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": "ses_dev", "pm": "PM-x"}) + "\n")
        self.llamadas = []
        self.borradas = []

        def ejecutar(operacion, sid=None, datos=None, params=None):
            self.llamadas.append((operacion, sid))
            if operacion == "session.form.list":
                return [{"id": "f1", "sessionID": sid, "title": "t",
                         "metadata": {"kind": "question"}, "fields": []}]
            if operacion == "session.form.cancel":
                assert params == {"formID": "q1"}, params
                return {"canceled": True}
            return {"ok": True}

        mod = _cargar("opencode", "opencode")
        self.h = mod.crear(self.root, db_path=self.db_path, ejecutar=ejecutar,
                           borrar_fn=self.borradas.append)
        self.mod = mod

    def tearDown(self):
        self.db.close()
        self.tmp.cleanup()

    def test_sesiones_y_encontrar(self):
        sids = {s["id"]: s for s in self.h.sesiones(self.root)}
        self.assertIn("ses_dev", sids)
        self.assertEqual(sids["ses_dev"]["rol"], "dev")
        self.assertEqual(sids["ses_dev"]["buzon"], "PM-x")
        self.assertEqual(sids["ses_dev"]["ticket"], "T-5")
        self.assertEqual(self.h.encontrar(self.root, "PM-x"), "ses_pm")

    def test_estado_y_enviar(self):
        self.assertEqual(self.h.estado("ses_pm")["estado"], "inactiva")
        self.assertEqual(self.h.estado("ses_dev")["estado"], "ocupada")
        self.assertEqual(self.h.estado("ses_nadie")["estado"], "muerta")
        self.assertTrue(self.h.enviar("ses_pm", "hola"))
        with self.assertRaises(puerto.SesionOcupada):
            self.h.enviar("ses_dev", "hola")
        with self.assertRaises(puerto.SesionMuerta):
            self.h.enviar("ses_nadie", "hola")

    def test_ultimo_turno_herramientas_shell_y_cuando(self):
        turno = self.h.ultimo_turno("ses_dev")
        self.assertIn("T-5", turno["prompt"])
        self.assertEqual(turno["herramientas"][0]["tool"], "Bash")
        self.assertTrue(turno["herramientas"][0]["inicio"])
        self.assertEqual(turno["shell"], ["sleep 60"])
        self.assertTrue(turno["cuando"])
        with self.assertRaises(KeyError):
            self.h.ultimo_turno("ses_nadie")

    def test_interrumpir_preguntas_y_cancelar(self):
        self.assertTrue(self.h.interrumpir("ses_dev"))
        self.assertFalse(self.h.interrumpir("ses_pm"))
        with self.assertRaises(puerto.SesionMuerta):
            self.h.interrumpir("ses_nadie")
        forms = self.h.preguntas("ses_dev")
        self.assertEqual([f["id"] for f in forms], ["f1"])
        self.assertTrue(forms[0]["desde"])
        self.assertTrue(self.h.cancelar_pregunta("ses_dev", "q1"))

    def test_archivar_y_borrar(self):
        destino = os.path.join(self.tmp.name, "archivo")
        self.assertEqual(self.h.archivar("ses_dev", destino), destino)
        self.assertTrue(self.h.borrar("ses_dev"))
        self.assertEqual(self.borradas, ["ses_dev"])
        self.assertFalse(self.h.borrar("ses_nadie"))
        with self.assertRaises(KeyError):
            self.h.archivar("ses_nadie", destino)

    def test_lanzar_y_guard_son_pasos_4_y_5(self):
        # lanzar es parte del contrato de main: el pipeline lo reserva y lo
        # ejecuta mediante este puerto cuando la capacidad está declarada.
        self.assertIn(puerto.LANZAR, self.h.CAPACIDADES)
        with self.assertRaises(puerto.NoSoportado):
            self.h.instalar_guard(self.project)


class ClaudePuertoTest(unittest.TestCase):
    SID = "11111111-2222-3333-4444-555555555555"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.proj = os.path.join(self.tmp.name, "projects", "surf")
        os.makedirs(self.proj)
        pm_sessions.save(self.root, {"PM-cc": {"harness": "claude", "id": self.SID}})
        user = {"type": "user", "uuid": "u1", "timestamp": "2026-11-18T20:00:01Z",
                "entrypoint": "sdk-cli", "turnOrigin": "sdk", "promptSource": "sdk",
                "cwd": "/tmp/wt-1", "sessionId": self.SID,
                "message": {"role": "user", "content": "haz T-7"}}
        asis = {"type": "assistant", "uuid": "a1", "timestamp": "2026-11-18T20:00:02Z",
                "sessionId": self.SID,
                "message": {"role": "assistant",
                            "content": [{"type": "tool_use", "name": "Bash",
                                         "input": {"command": "make test"}}]}}
        self.jsonl = os.path.join(self.proj, self.SID + ".jsonl")
        with open(self.jsonl, "w", encoding="utf-8") as f:
            for e in (user, asis):
                f.write(json.dumps(e) + "\n")
        mod = _cargar("claude", "claude")
        self.mod = mod
        self.avisos = []

        def correr(cmd):
            class R:
                returncode = 0
                stdout = json.dumps({"session_id": self.SID})
                stderr = ""
            self.avisos.append(cmd)
            return R()

        self.h = mod.crear(self.root, proyectos=os.path.join(self.tmp.name, "projects"),
                           correr=correr, ocupada_fn=lambda sid: False)

    def tearDown(self):
        self.tmp.cleanup()

    def test_sesiones_encontrar_estado(self):
        sesiones = self.h.sesiones(self.root)
        self.assertEqual(len(sesiones), 1)
        self.assertEqual(sesiones[0]["buzon"], "PM-cc")
        self.assertEqual(sesiones[0]["directorio"], "/tmp/wt-1")
        self.assertEqual(self.h.encontrar(self.root, "PM-cc"), self.SID)
        self.assertEqual(self.h.estado(self.SID)["estado"], "inactiva")

    def test_enviar_y_ultimo_turno(self):
        self.assertTrue(self.h.enviar(self.SID, "hola"))
        self.assertTrue(any(self.SID in c for c in self.avisos[0]))
        turno = self.h.ultimo_turno(self.SID)
        self.assertEqual(turno["prompt"], "haz T-7")
        self.assertEqual(turno["herramientas"][0]["tool"], "Bash")
        self.assertEqual(turno["shell"], ["make test"])
        self.assertTrue(turno["cuando"])

    def test_ocupada_no_se_interfiere_y_muerta_se_informa(self):
        h = self.mod.crear(self.root,
                           proyectos=os.path.join(self.tmp.name, "projects"),
                           ocupada_fn=lambda sid: True)
        with self.assertRaises(puerto.SesionOcupada):
            h.enviar(self.SID, "hola")
        pm_sessions.save(self.root, {"PM-cc": {"harness": "claude", "id": "ses_app"}})
        with self.assertRaises(puerto.SesionMuerta):
            h.enviar("ses_app", "hola")
        self.assertEqual(h.estado("ses_app"), {"estado": "muerta", "desde": ""})
        with self.assertRaises(KeyError):
            h.estado("ses_nadie")

    def test_lo_no_soportado_se_declara(self):
        for llamada in (lambda: self.h.interrumpir(self.SID),
                        lambda: self.h.preguntas(self.SID),
                        lambda: self.h.cancelar_pregunta(self.SID, "q"),
                        lambda: self.h.archivar(self.SID, "/tmp/x"),
                        lambda: self.h.borrar(self.SID),
                        lambda: self.h.instalar_guard(self.tmp.name)):
            with self.assertRaises(puerto.NoSoportado):
                llamada()


class CodexPuertoTest(unittest.TestCase):
    SID = "hilo-1"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.home = os.path.join(self.tmp.name, "codex")
        os.makedirs(self.home)
        pm_sessions.save(self.root, {"PM-cx": {"harness": "codex", "id": self.SID}})
        db = sqlite3.connect(os.path.join(self.home, "queue_1.sqlite"))
        db.execute("create table queued_items (thread_id text)")
        db.commit()
        db.close()
        db = sqlite3.connect(os.path.join(self.home, "thread_history_1.sqlite"))
        db.execute("create table thread_turns (thread_id text, turn_id text,"
                   " rollout_ordinal integer, status text, started_at integer,"
                   " completed_at integer)")
        db.execute("insert into thread_turns values (?,?,?,?,?,?)",
                   (self.SID, "t1", 1, "completed", None, None))
        db.commit()
        db.close()
        with open(os.path.join(self.home, "session_index.jsonl"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"id": self.SID, "thread_name": "hilo",
                                "updated_at": "2026-11-18T20:00:00Z"}) + "\n")
        self._co = os.environ.get("CODEX_BIN")
        os.environ["CODEX_BIN"] = "/bin/false"
        mod = _cargar("codex", "codex")
        self.mod = mod

        def correr(cmd, **kw):
            class R:
                returncode = 0
                stdout = ""
                stderr = ""
            return R()

        self.h = mod.crear(self.root, home=self.home, correr=correr)

    def tearDown(self):
        if self._co is None:
            os.environ.pop("CODEX_BIN", None)
        else:
            os.environ["CODEX_BIN"] = self._co
        self.tmp.cleanup()

    def test_sesiones_encontrar_estado_y_turno(self):
        sesiones = self.h.sesiones(self.root)
        self.assertEqual([(s["buzon"], s["id"]) for s in sesiones], [("PM-cx", self.SID)])
        self.assertEqual(self.h.encontrar(self.root, "PM-cx"), self.SID)
        self.assertEqual(self.h.estado(self.SID)["estado"], "inactiva")
        turno = self.h.ultimo_turno(self.SID)
        self.assertEqual(turno["herramientas"], [])
        self.assertTrue(turno["cuando"])
        self.assertTrue(self.h.enviar(self.SID, "hola"))

    def test_cola_pendiente_cuenta_ocupada(self):
        db = sqlite3.connect(os.path.join(self.home, "queue_1.sqlite"))
        db.execute("insert into queued_items values (?)", (self.SID,))
        db.commit()
        db.close()
        self.assertEqual(self.h.estado(self.SID)["estado"], "ocupada")
        with self.assertRaises(puerto.SesionOcupada):
            self.h.enviar(self.SID, "hola")
        with self.assertRaises(KeyError):
            self.h.estado("hilo-nadie")

    def test_lo_no_soportado_se_declara(self):
        self.assertIn(puerto.LANZAR, self.h.CAPACIDADES)
        for llamada in (lambda: self.h.interrumpir(self.SID),
                        lambda: self.h.preguntas(self.SID),
                        lambda: self.h.cancelar_pregunta(self.SID, "q"),
                        lambda: self.h.archivar(self.SID, "/tmp/x"),
                        lambda: self.h.borrar(self.SID),
                        lambda: self.h.instalar_guard(self.tmp.name)):
            with self.assertRaises(puerto.NoSoportado):
                llamada()


if __name__ == "__main__":
    unittest.main()
