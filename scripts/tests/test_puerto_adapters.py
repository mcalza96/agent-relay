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
    ID_CORTO = "ab12cd34"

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
        self.agentes = []
        self.observados = []

        def correr(cmd):
            class R:
                returncode = 0
                stderr = ""
                stdout = ""
            r = R()
            self.avisos.append(list(cmd))
            if "agents" in cmd and "--json" in cmd:
                r.stdout = json.dumps(self.agentes)
            elif "stop" in cmd or "rm" in cmd:
                r.stdout = ""
            else:
                r.stdout = json.dumps({"session_id": self.SID})
            return r

        self.correr = correr
        self.proyectos = os.path.join(self.tmp.name, "projects")
        self.h = mod.crear(self.root, proyectos=self.proyectos, correr=correr,
                           ocupada_fn=lambda sid: False, binario="/fake/claude")

    def tearDown(self):
        self.tmp.cleanup()

    def _con_agente(self, ocupada):
        """Harness con un agente en espera de entrada (pregunta colgada)."""
        self.agentes = [{"id": self.ID_CORTO, "sessionId": self.SID,
                         "status": "waiting", "state": "blocked",
                         "waitingFor": "input needed", "startedAt": 1795217600000}]
        return self.mod.crear(self.root, proyectos=self.proyectos, correr=self.correr,
                              ocupada_fn=lambda sid: ocupada, binario="/fake/claude")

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
        h = self.mod.crear(self.root, proyectos=self.proyectos,
                           ocupada_fn=lambda sid: True)
        with self.assertRaises(puerto.SesionOcupada):
            h.enviar(self.SID, "hola")
        pm_sessions.save(self.root, {"PM-cc": {"harness": "claude", "id": "ses_app"}})
        with self.assertRaises(puerto.SesionMuerta):
            h.enviar("ses_app", "hola")
        self.assertEqual(h.estado("ses_app"), {"estado": "muerta", "desde": ""})
        with self.assertRaises(KeyError):
            h.estado("ses_nadie")

    def test_interrumpir_corta_solo_si_hay_turno(self):
        ocupada = self._con_agente(ocupada=True)
        self.assertTrue(ocupada.interrumpir(self.SID))
        self.assertIn(["/fake/claude", "stop", self.ID_CORTO], self.avisos)
        antes = len(self.avisos)
        inactiva = self._con_agente(ocupada=False)
        self.assertFalse(inactiva.interrumpir(self.SID))
        self.assertEqual(len(self.avisos), antes)
        with self.assertRaises(puerto.SesionMuerta):
            inactiva.interrumpir("ses_nadie")

    def test_preguntas_se_listan_y_cancelar_no_corta_sesion(self):
        h = self._con_agente(ocupada=False)
        abiertas = h.preguntas(self.SID)
        self.assertEqual([p["id"] for p in abiertas], [self.ID_CORTO])
        self.assertEqual(abiertas[0]["texto"], "input needed")
        self.assertTrue(abiertas[0]["desde"])
        # candado: cancelar no puede mandar `stop` (mataria la sesion)
        self.avisos.clear()
        with self.assertRaises(puerto.NoSoportado):
            h.cancelar_pregunta(self.SID, self.ID_CORTO)
        self.assertEqual(self.avisos, [])
        self.agentes = []
        self.assertEqual(h.preguntas(self.SID), [])

    def test_archivar_y_borrar(self):
        import archivo_sesiones
        destino = os.path.join(self.tmp.name, "archivo")
        self.assertEqual(self.h.archivar(self.SID, destino), destino)
        gestion = os.path.dirname(os.path.abspath(destino))
        ruta = os.path.join(gestion, archivo_sesiones.DIR)
        archivos = []
        for carpeta, _, nombres in os.walk(ruta):
            archivos.extend(os.path.join(carpeta, n) for n in nombres)
        self.assertTrue(any(n.endswith(self.SID + ".jsonl.gz") for n in archivos))
        with open(os.path.join(ruta, "metricas.jsonl"), encoding="utf-8") as f:
            fila = json.loads(f.readline())
        self.assertEqual(set(fila), set(archivo_sesiones.CAMPOS))
        self.assertEqual(fila["gen_ai.conversation.id"], self.SID)
        # La traducción del transcript llegó al núcleo: tool_use -> herramienta.
        self.assertEqual(fila["gen_ai.invoke_agent.tool_calls"], 1)
        self.assertEqual(fila["herramientas"]["Bash"]["n"], 1)
        with self.assertRaises(KeyError):
            self.h.archivar("ses_nadie", destino)
        h = self._con_agente(ocupada=False)
        self.assertTrue(h.borrar(self.SID))
        self.assertIn(["/fake/claude", "rm", self.ID_CORTO], self.avisos)
        self.assertFalse(h.borrar("ses_nadie"))

    def test_lanzar_devuelve_el_sid_y_avisa(self):
        def ejecutar(cmd, texto, directorio, al_ver, leer):
            self.assertIn("--bg", cmd)
            al_ver(leer('{"session_id": "ses-dev"}'))
            return "", "", 0

        pedido = {"buzon": "PM-cc", "rol": "dev", "ticket": "T-8", "padre": None,
                  "titulo": "dev T-8", "directorio": "/tmp/wt-8", "prompt": "haz T-8",
                  "binario": "/fake/claude", "ejecutar": ejecutar,
                  "al_observar": self.observados.append}
        self.assertEqual(self.h.lanzar(pedido), "ses-dev")
        self.assertEqual(self.observados, ["ses-dev"])

    def test_instalar_guard_sigue_pendiente(self):
        self.assertNotIn(puerto.GUARD, self.h.capacidades)
        with self.assertRaises(puerto.NoSoportado):
            self.h.instalar_guard(self.tmp.name)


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
        db.execute("create table queued_items (thread_id text, created_at_ms integer)")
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
        import time as _t
        import umbrales as _u
        ahora_ms = int(_t.time() * 1000)
        db = sqlite3.connect(os.path.join(self.home, "queue_1.sqlite"))
        db.execute("insert into queued_items values (?, ?)",
                   (self.SID, ahora_ms))
        db.commit()
        db.close()
        self.assertEqual(self.h.estado(self.SID)["estado"], "ocupada")
        with self.assertRaises(puerto.SesionOcupada):
            self.h.enviar(self.SID, "hola")
        with self.assertRaises(KeyError):
            self.h.estado("hilo-nadie")
        # COLA-RANCIA: el item rancio sin turno en curso no ocupa.
        rancio_ms = ahora_ms - 2 * int(_u.POR_DEFECTO["codex_ocupada_frescura_s"]) * 1000
        db = sqlite3.connect(os.path.join(self.home, "queue_1.sqlite"))
        db.execute("update queued_items set created_at_ms = ? where thread_id = ?",
                   (rancio_ms, self.SID))
        db.commit()
        db.close()
        self.assertEqual(self.h.estado(self.SID)["estado"], "inactiva")

    def test_lo_no_soportado_se_declara(self):
        self.assertIn(puerto.LANZAR, self.h.CAPACIDADES)
        for llamada in (lambda: self.h.interrumpir(self.SID),
                        lambda: self.h.preguntas(self.SID),
                        lambda: self.h.cancelar_pregunta(self.SID, "q"),
                        lambda: self.h.instalar_guard(self.tmp.name)):
            with self.assertRaises(puerto.NoSoportado):
                llamada()

    def test_archiva_rollout_y_borra(self):
        import archivo_sesiones
        # Rollout falso en el home: ni CLI ni red, solo el archivo leído por
        # el adapter y entregado al chokepoint del núcleo.
        roll = os.path.join(self.home, "sessions", "2026", "11", "18",
                           f"rollout-2026-11-18T00-00-00-{self.SID}.jsonl")
        os.makedirs(os.path.dirname(roll))
        with open(roll, "w", encoding="utf-8") as f:
            f.write(json.dumps({"type": "session_meta", "payload": {
                "id": self.SID, "timestamp": "2026-11-18T20:00:00Z",
                "cwd": "/tmp/wt"}}) + "\n")
            f.write(json.dumps({"type": "event_msg", "payload": {
                "type": "user_message", "message": "hola"}}) + "\n")
        destino = os.path.join(self.tmp.name, "archivo")
        self.assertEqual(self.h.archivar(self.SID, destino), destino)
        ruta = os.path.join(self.tmp.name, archivo_sesiones.DIR)
        with open(os.path.join(ruta, "metricas.jsonl"), encoding="utf-8") as f:
            fila = json.loads(f.readline())
        self.assertEqual(set(fila), set(archivo_sesiones.CAMPOS))
        self.assertEqual(fila["gen_ai.conversation.id"], self.SID)
        # Sin rollout con mensajes, el índice aporta título y fecha (sin inventar).
        self.assertEqual(fila["titulo"], "hilo")
        self.assertTrue(fila["inicio"])
        self.assertTrue(os.path.isfile(os.path.join(self.tmp.name, fila["archivo"])))
        with self.assertRaises(KeyError):
            self.h.archivar("hilo-nadie", destino)
        self.assertTrue(self.h.borrar(self.SID))
        self.assertFalse(os.path.exists(roll))
        self.assertFalse(self.h.borrar("hilo-nadie"))


if __name__ == "__main__":
    unittest.main()
