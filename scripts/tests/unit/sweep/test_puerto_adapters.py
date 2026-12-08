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
import worktree_fixture  # noqa: E402  # RUST-84B
from integracion import integracion  # noqa: E402  # RUST-84B

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _cargar(nombre, harness):
    spec = importlib.util.spec_from_file_location(
        f"puerto_{nombre}_test", os.path.join(ADAPTERS, harness, "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[f"puerto_{nombre}_test"] = mod
    spec.loader.exec_module(mod)
    return mod


def _cargar_wake(nombre):
    """El driver opencode, que es donde vive la única `_db()` y find_all_sessions."""
    spec = importlib.util.spec_from_file_location(
        f"wake_{nombre}_test", os.path.join(ADAPTERS, "opencode", "wake.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[f"wake_{nombre}_test"] = mod
    spec.loader.exec_module(mod)
    return mod


class OpencodePuertoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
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

    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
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
        pm_sessions.save(self.root, {
            "PM-cc": {"harness": "claude", "id": "ses_app"},
            "PM-sin": {"harness": "claude", "id": "ses_sin_transcript"}})
        with self.assertRaises(puerto.SesionMuerta):
            h.enviar("ses_sin_transcript", "hola")
        self.assertEqual(h.estado("ses_sin_transcript"), {"estado": "muerta", "desde": ""})
        # Transcript interactivo (entrypoint=cli, turnOrigin=human): viva,
        # pero no se puede despertar por CLI. Reemplaza 1:1 el assert de muerta.
        user = {"type": "user", "uuid": "u2", "timestamp": "2026-11-27T10:00:01Z",
                "entrypoint": "cli", "turnOrigin": "human", "promptSource": "typed",
                "cwd": "/tmp/costos", "sessionId": "ses_app",
                "message": {"role": "user", "content": "hola"}}
        with open(os.path.join(self.proyectos, "surf", "ses_app.jsonl"),
                  "w", encoding="utf-8") as f:
            f.write(json.dumps(user) + "\n")
        estado = h.estado("ses_app")
        self.assertEqual({k: v for k, v in estado.items() if k != "desde"},
                         {"estado": "ocupada", "despertable": False})
        # `enviar` ya no levanta SesionMuerta ante un transcript de app.
        try:
            self.h.enviar("ses_app", "hola")
        except puerto.SesionMuerta:
            self.fail("enviar no debe levantar SesionMuerta con transcript de app")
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

    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_archivar_y_borrar(self):
        import core.session_archive as archivo_sesiones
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

    def test_estado_de_un_dev_sale_de_claude_agents(self):
        # DEV-CLAUDE-SID: el dev no está en el registro de PMs; descartar/cerrar exigen su estado.
        dev = "99999999-2222-3333-4444-555555555555"
        with open(os.path.join(self.proj, dev + ".jsonl"), "w", encoding="utf-8") as f:
            f.write("{}\n")
        self.agentes = [{"id": "dd99", "sessionId": dev, "kind": "background", "status": "busy"}]
        self.assertEqual(self.h.estado(dev)["estado"], "ocupada")
        self.assertTrue(self.h.interrumpir(dev))  # descartar --detener on a claude dev
        self.assertIn(["/fake/claude", "stop", "dd99"], self.avisos)
        self.agentes = []  # detenido: ya no aparece en `claude agents`
        self.assertEqual(self.h.estado(dev)["estado"], "inactiva")
        with self.assertRaises(KeyError):
            self.h.estado("sin-transcript")

    def test_lanzar_resuelve_el_id_corto_del_cli(self):
        # DEV-CLAUDE-SID: `claude --bg` imprime `claude logs <id corto>`, no JSON.
        self.agentes = [{"id": self.ID_CORTO, "sessionId": self.SID, "kind": "background"}]

        def ejecutar(cmd, texto, directorio, al_ver, leer):
            for linea in ("Starting background service…", f"  claude logs {self.ID_CORTO}   show recent output"):
                sid = leer(linea)
                if sid:
                    al_ver(sid)
            return "", "", 0

        sid = self.h.lanzar({"buzon": "PM-cc", "rol": "dev", "ticket": "T-9", "padre": None,
                             "titulo": "dev T-9", "directorio": "/tmp/wt-9", "prompt": "haz T-9",
                             "binario": "/fake/claude", "ejecutar": ejecutar,
                             "al_observar": self.observados.append})
        self.assertEqual(sid, self.SID)
        self.assertEqual(self.observados, [self.SID])

    def test_lanzar_pasa_el_modelo_del_pedido(self):
        vistos = []

        def ejecutar(cmd, texto, directorio, al_ver, leer):
            vistos.append(list(cmd))
            al_ver(leer('{"session_id": "ses-dev"}'))
            return "", "", 0

        base = {"buzon": "PM-cc", "rol": "dev", "ticket": "T-9", "padre": None,
                "titulo": "dev T-9", "directorio": "/tmp/wt-9", "prompt": "haz T-9",
                "binario": "/fake/claude", "ejecutar": ejecutar,
                "al_observar": self.observados.append}
        self.h.lanzar(dict(base, modelo="claude-sonnet-5-5"))
        self.h.lanzar(base)
        self.assertEqual(vistos[0][vistos[0].index("--model") + 1], "claude-sonnet-5-5")
        self.assertNotIn("--model", vistos[1])

    def test_dev_lanzado_lleva_el_guard(self):
        # DEV-CLAUDE-GUARD: el worktree no tiene `.claude/`; el guard va por --settings.
        self.assertIn(puerto.GUARD, self.h.capacidades)
        vistos = []

        def ejecutar(cmd, texto, directorio, al_ver, leer):
            vistos.append(list(cmd))
            al_ver(leer('{"session_id": "ses-dev"}'))
            return "", "", 0

        self.h.lanzar({"buzon": "PM-cc", "rol": "dev", "ticket": "T-9", "padre": None,
                       "titulo": "dev T-9", "directorio": "/tmp/wt-9", "prompt": "haz T-9",
                       "binario": "/fake/claude", "ejecutar": ejecutar,
                       "al_observar": self.observados.append})
        ajustes = json.loads(vistos[0][vistos[0].index("--settings") + 1])
        (entrada,) = ajustes["hooks"]["PreToolUse"]
        self.assertIn("guard-puerto", entrada["hooks"][0]["command"])
        self.assertIn("Bash", entrada["matcher"])
        self.assertEqual(ajustes["env"]["AGENT_RELAY_BUZON"], "PM-cc")  # no hereda el del repo
        self.assertTrue(self.h.instalar_guard(self.tmp.name).endswith("settings.json"))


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
        import core.thresholds as _u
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

    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_archiva_rollout_y_borra(self):
        import core.session_archive as archivo_sesiones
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


# --- LECTURA-ACOTADA: candado de complejidad por sid ------------------------
# Una sola regla para todos los adapters: la misma primitiva corre con N y con
# 10N sesiones ajenas y el conteo de instrucciones VM de SQLite no cambia.
# Cada adapter aporta solo su contador (cómo envolver sus conexiones) y su
# fixture; no hay una copia del test por adapter.

class _Instrucciones:
    """Contador de instrucciones VM de las conexiones que abre el adapter.

    Envuelve el `set_progress_handler` del plazo sin quitarlo: con paso 1 cada
    instrucción cuenta una vez. Parchea `sqlite3.connect` solo dentro del contexto.
    """

    def __enter__(self):
        self._real = sqlite3.connect
        self.conexiones = []
        exterior = self

        class Conteo(sqlite3.Connection):
            def __init__(self, *args, **kw):
                super().__init__(*args, **kw)
                self.instrucciones = 0
                # Un adapter sin `_db()` (el código anterior al fix) no pone
                # handler: el contador se instala igual, para que el candado
                # también pueda fallar en rojo, no solo medir el árbol arreglado.
                super().set_progress_handler(self._cuenta, 1)

            def _cuenta(self):
                self.instrucciones += 1
                return 0

            def set_progress_handler(self, cb, pasos):
                def medido():
                    self.instrucciones += 1
                    return cb() if cb else 0

                super().set_progress_handler(medido, 1)

        def conecta(*args, **kw):
            kw["factory"] = Conteo
            db = exterior._real(*args, **kw)
            exterior.conexiones.append(db)
            return db

        sqlite3.connect = conecta
        return self

    def __exit__(self, *exc):
        sqlite3.connect = self._real

    def total(self):
        return sum(getattr(c, "instrucciones", 0) for c in self.conexiones)


_ESQUEMA_OPENCODE = (
    "create table session_v2 (id text primary key, parent_id text, title text,"
    " directory text, time_archived int, time_busy int, time_idle int, time_created int);"
    "create table session_message (id text primary key, session_id text, type text,"
    " seq int, time_created int, time_updated int, data text);"
    # índices de producción (verificados en ~/.local/share/opencode/opencode.db):
    # sin ellos una consulta acotada también escalaría y el candado no mediría
    # la forma de la consulta sino el esquema del fixture.
    "create index session_v2_parent_idx on session_v2(parent_id);"
    "create unique index session_message_session_seq_idx on session_message(session_id, seq);"
    "create index session_message_session_type_seq_idx on session_message(session_id, type, seq);"
    "create index session_message_session_time_created_id_idx"
    " on session_message(session_id, time_created, id);"
    "create index session_message_time_created_idx on session_message(time_created);")

_ESQUEMA_CODEX = (
    "create table queued_items (id text primary key, thread_id text, payload text,"
    " queue_order integer, created_at_ms integer);"
    "create unique index queued_items_thread_order_idx on queued_items(thread_id, queue_order);"
    "create table thread_turns (thread_id text, turn_id text, rollout_ordinal integer,"
    " status text, started_at integer, completed_at integer, primary key(thread_id, turn_id));"
    "create unique index idx_thread_turns_page on thread_turns(thread_id, rollout_ordinal);")

_SID = {"opencode": "ses_objetivo", "codex": "hilo-objetivo"}


def _fixture_opencode(n, tmp=None):
    """N sesiones ajenas top-level con mensajes; la objetivo tiene su historial."""
    tmp = tmp or tempfile.TemporaryDirectory()
    project = os.path.join(tmp.name, "proj")
    root = os.path.join(project, "inbox")
    os.makedirs(os.path.join(root, ".lanzar"))
    os.makedirs(os.path.join(project, ".git"))
    with open(str(config_local(project)), "w") as f:
        f.write('gestion = "."\n')
    pm_sessions.save(root, {"PM-x": {"harness": "opencode", "id": _SID["opencode"]}})
    dbp = os.path.join(tmp.name, "opencode.db")
    db = sqlite3.connect(dbp)
    db.executescript(_ESQUEMA_OPENCODE)
    ahora = 1795217600000
    db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
               (_SID["opencode"], None, "PM-x", project, None, 1, 2, ahora))
    db.execute("insert into session_message values (?,?,?,?,?,?,?)",
               ("m1", _SID["opencode"], "user", 0, ahora, ahora,
                json.dumps({"text": "TO: PM-x"})))
    db.execute("insert into session_message values (?,?,?,?,?,?,?)",
               ("m2", _SID["opencode"], "assistant", 1, ahora, ahora,
                json.dumps({"content": [{"type": "tool", "tool": "Bash",
                                          "state": {"status": "running",
                                                    "input": {"command": "sleep 60"}}}]})))
    for i in range(n):
        sid = f"ses_ajena{i}"
        db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                   (sid, None, "otra", project, None, 0, 1, ahora - i))
        db.execute("insert into session_message values (?,?,?,?,?,?,?)",
                   (f"ma{i}", sid, "assistant", 0, ahora - i, ahora - i,
                    json.dumps({"content": [{"type": "text", "text": "hola"}]})))
    db.commit()
    db.close()
    mod = _cargar("opencode_complejidad", "opencode")
    h = mod.crear(root, db_path=dbp, ejecutar=lambda *a, **k: {"ok": True},
                  borrar_fn=lambda *_: None)
    return h, tmp.cleanup, os.path.join(tmp.name, "archivo")


def _fixture_codex(n, tmp=None):
    """N hilos ajenos con turnos y cola; el objetivo tiene un turno completado."""
    tmp = tmp or tempfile.TemporaryDirectory()
    root = os.path.join(tmp.name, "inbox")
    home = os.path.join(tmp.name, "codex")
    os.makedirs(root)
    os.makedirs(home)
    pm_sessions.save(root, {"PM-cx": {"harness": "codex", "id": _SID["codex"]}})
    dbq = sqlite3.connect(os.path.join(home, "queue_1.sqlite"))
    dbq.executescript(_ESQUEMA_CODEX.split("create table thread_turns")[0])
    dbq.commit()
    dbq.close()
    dbt = sqlite3.connect(os.path.join(home, "thread_history_1.sqlite"))
    dbt.executescript(_ESQUEMA_CODEX.split("create table queued_items")[0] +
                      "create table thread_turns (thread_id text, turn_id text,"
                      " rollout_ordinal integer, status text, started_at integer,"
                      " completed_at integer, primary key(thread_id, turn_id));"
                      "create unique index idx_thread_turns_page"
                      " on thread_turns(thread_id, rollout_ordinal);")
    dbt.execute("insert into thread_turns values (?,?,?,?,?,?)",
                (_SID["codex"], "t1", 1, "completed", None, None))
    for i in range(n):
        dbt.execute("insert into thread_turns values (?,?,?,?,?,?)",
                    (f"hilo_ajeno{i}", f"u{i}", 1, "completed", None, None))
    dbt.commit()
    dbt.close()
    # Sin `updated_at`: `_datos_archivo` cae a thread_turns (consulta sqlite).
    with open(os.path.join(home, "session_index.jsonl"), "w", encoding="utf-8") as f:
        f.write(json.dumps({"id": _SID["codex"], "thread_name": "hilo"}) + "\n")
    anterior = os.environ.get("CODEX_BIN")
    os.environ["CODEX_BIN"] = "/bin/false"

    def limpiar():
        if anterior is None:
            os.environ.pop("CODEX_BIN", None)
        else:
            os.environ["CODEX_BIN"] = anterior
        tmp.cleanup()

    mod = _cargar("codex_complejidad", "codex")

    class R:
        returncode = 0
        stdout = ""
        stderr = ""

    h = mod.crear(root, home=home, correr=lambda *a, **k: R())
    return h, limpiar, os.path.join(tmp.name, "archivo")


class ComplejidadPorSidTest(unittest.TestCase):
    N = 20
    ADAPTERS = {
        "opencode": (_fixture_opencode,
                     ("estado", "ultimo_turno", "detalle_sesion", "commits", "archivar")),
        "codex": (_fixture_codex, ("estado", "ultimo_turno", "archivar")),
    }

    def _medir(self, nombre, primitiva, n):
        fixture = self.ADAPTERS[nombre][0]
        h, limpiar, destino = fixture(n)
        try:
            with _Instrucciones() as contador:
                args = (_SID[nombre], destino) if primitiva == "archivar" else (_SID[nombre],)
                getattr(h, primitiva)(*args)
            return contador.total()
        finally:
            limpiar()

    @integracion
    @worktree_fixture.lento("binario relay real: las firmas se deciden en Rust (RUST-84B)")
    def test_instrucciones_no_cambian_con_10n_sesiones_ajenas(self):
        for nombre, (_, primitivas) in self.ADAPTERS.items():
            for primitiva in primitivas:
                with self.subTest(adapter=nombre, primitiva=primitiva):
                    base = self._medir(nombre, primitiva, self.N)
                    grande = self._medir(nombre, primitiva, 10 * self.N)
                    self.assertEqual(base, grande,
                                     f"{nombre}.{primitiva}: {base} con N, {grande} con 10N")


class PlazoLecturaTest(unittest.TestCase):
    def test_consulta_larga_se_corta_y_la_pasada_sigue(self):
        mod = _cargar_wake("plazo")
        tmp = tempfile.TemporaryDirectory()
        dbp = os.path.join(tmp.name, "opencode.db")
        db = sqlite3.connect(dbp)
        db.execute("create table t (id text primary key, data text)")
        db.executemany("insert into t values (?,?)",
                       [(str(i), "x" * 200) for i in range(40000)])
        db.commit()
        db.close()
        mod.PLAZO_DB_S = 0.01  # 40k filas con LIKE tardan ~0,04 s con paso 1
        mod.PASO_DB = 1
        vistas = []
        try:
            for sid, consulta in (("larga", "select * from t where data like '%x%'"),
                                  ("corta", "select id from t where id = '1'")):
                conex = mod._db(dbp)
                try:
                    conex.execute(consulta).fetchall()
                    vistas.append(sid)
                except sqlite3.OperationalError as exc:
                    self.assertEqual(str(exc), "interrupted")
                finally:
                    conex.close()
            # La consulta cortada no detuvo la pasada: siguió con la siguiente.
            self.assertEqual(vistas, ["corta"])
        finally:
            mod.PLAZO_DB_S = 60
            mod.PASO_DB = 100_000
            tmp.cleanup()


class FallbackFindAllTest(unittest.TestCase):
    """La rama de respaldo no mide el tamaño de session_message."""

    def test_instrucciones_no_cambian_con_10n_ajenas(self):
        mod = _cargar_wake("fallback")
        tmp = tempfile.TemporaryDirectory()
        root = os.path.join(tmp.name, "inbox")
        os.makedirs(root)
        dbp = os.path.join(tmp.name, "opencode.db")
        db = sqlite3.connect(dbp)
        db.executescript(_ESQUEMA_OPENCODE)
        ahora = 1795217600000
        db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                   ("objetivo", None, "PM-x", root, None, 0, 1, ahora))
        db.execute("insert into session_message values (?,?,?,?,?,?,?)",
                   ("m1", "objetivo", "assistant", 0, ahora, ahora,
                    json.dumps({"content": [{"type": "tool", "tool": "Bash",
                                             "state": {"input": {
                                                 "command":
                                                 f"python3 inbox.py read {root} PM-x"}}}]})))
        db.commit()

        ya = 0

        def medir(n):
            nonlocal ya
            for i in range(ya, n):
                sid = f"ajena{i}"
                db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                           (sid, "objetivo", "hija", root, None, 0, 1, ahora))
                db.execute("insert into session_message values (?,?,?,?,?,?,?)",
                           (f"a{i}", sid, "assistant", 0, ahora, ahora,
                            json.dumps({"content": [{"type": "text", "text": "hola"}]})))
            ya = n
            db.commit()
            contador = [0]

            def progreso():
                contador[0] += 1
                return 0

            db.set_progress_handler(progreso, 1)
            try:
                sids = mod._find_all_sessions(db, root, "PM-x")
            finally:
                db.set_progress_handler(None, 0)
            self.assertEqual(sids, ["objetivo"])
            return contador[0]

        try:
            base = medir(20)
            grande = medir(180)
            # El plan de SQLite puede cambiar de índice al crecer la tabla
            # (verificado: 63 -> 48 instrucciones con el mismo `session_id`);
            # lo prohibido es crecer con la base, no esa variación de plan.
            self.assertLess(max(base, grande), 2 * min(base, grande),
                            f"fallback: {base} instrucciones con N, {grande} con 10N")
        finally:
            db.close()
            tmp.cleanup()


class ConectarAnclaPluginTest(unittest.TestCase):
    """Candado 5: `conectar_ancla` habilita el plugin sin perder lo ajeno."""

    def test_fusiona_marketplace_plugin_y_argv_y_es_idempotente(self):
        mod = _cargar("claude_ancla", "claude")
        with tempfile.TemporaryDirectory() as repo:
            ruta = os.path.join(repo, ".claude", "settings.json")
            os.makedirs(os.path.dirname(ruta))
            previo = {
                "hooks": {"PreToolUse": [{"hooks": [
                    {"type": "command", "command": "guard ajeno"}]}]},
                "permissions": {"allow": ["Bash(ls *)"]},
                "enabledPlugins": {"otro@market": False},
            }
            with open(ruta, "w", encoding="utf-8") as f:
                json.dump(previo, f)
            comando = "/usr/bin/python3 /skill/scripts/relay.py ancla"
            self.assertTrue(mod.conectar_ancla(repo, comando))
            with open(ruta, encoding="utf-8") as f:
                actual = json.load(f)
            self.assertEqual(actual["hooks"]["PreToolUse"], previo["hooks"]["PreToolUse"])
            self.assertEqual(actual["permissions"], previo["permissions"])
            self.assertFalse(actual["enabledPlugins"]["otro@market"])
            self.assertTrue(actual["enabledPlugins"]["buzon-relay@agent-relay"])
            fuente = actual["extraKnownMarketplaces"]["agent-relay"]["source"]
            self.assertEqual(fuente["source"], "directory")
            self.assertTrue(os.path.isdir(fuente["path"]))
            self.assertEqual(json.loads(actual["env"]["AGENT_RELAY_RELAY"]),
                             ["/usr/bin/python3", "/skill/scripts/relay.py"])
            self.assertTrue(any(
                h.get("command") == comando
                for e in actual["hooks"]["SessionStart"] for h in e.get("hooks", [])))
            with open(ruta, encoding="utf-8") as f:
                primero = f.read()
            self.assertTrue(mod.conectar_ancla(repo, comando))
            with open(ruta, encoding="utf-8") as f:
                self.assertEqual(f.read(), primero)


if __name__ == "__main__":
    unittest.main()
