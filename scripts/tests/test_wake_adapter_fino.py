"""SWEEP-DETECCION-COMUN: el sweep reusa la detección del núcleo por el puerto.

Candados del ticket (rojo-sin-fix primero contra la base, verde después):
- con ambos disparadores, un dev terminado genera un solo aviso (la segunda
  llamada no repite lectura de historial);
- con el plugin apagado, el sweep detecta y avisa igual, con su evidencia;
- fallo de envío reintentable; vigente/pendiente protegidos;
- el candado del puerto usa el harness falso y conserva la cobertura de la
  ruta de OpenCode retirada (ReapJob/cal27/cal29/candados/buzon portados).

Sin red ni CLI real: SQLite + buzón temporal. `wake.DB` se liga en el def de
`detectar_terminados`, así que cada test pasa su base explícita.
"""
import ast
import importlib.util
import json
import os
import sqlite3
import sys
import tempfile
import time
import unittest
from unittest import mock

from integracion import salta_en_rapido

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
sys.path.insert(0, SCRIPTS)
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import barrido  # noqa: E402
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import umbrales  # noqa: E402
import wake  # noqa: E402
import wake_nucleo  # noqa: E402


puerto_opencode = wake._puerto_mod()


def _cargar_falso():
    spec = importlib.util.spec_from_file_location(
        "puerto_falso_fino", os.path.join(ADAPTERS, "falso", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules["puerto_falso_fino"] = mod
    spec.loader.exec_module(mod)
    return mod


@salta_en_rapido
class DeteccionComunTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        self._db_antes = wake.DB
        wake.DB = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(wake.DB)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        self.db.commit()
        self.now = int(time.time() * 1000)
        self.historial = []

    def tearDown(self):
        self.db.close()
        wake.DB = self._db_antes
        self.tmp.cleanup()

    def h(self):
        h = puerto_opencode.crear(self.root, db_path=wake.DB)
        orig_turno, orig_job = h.ultimo_turno, h.trabajo_pendiente

        def turno(sid):
            self.historial.append(("turno", sid))
            return orig_turno(sid)

        def job(sid):
            self.historial.append(("job", sid))
            return orig_job(sid)

        h.ultimo_turno, h.trabajo_pendiente = turno, job
        return h

    def dev(self, sid, ticket="T-1", pm="PM-x", idle_ms_ago=30_000, busy_ms_ago=90_000,
            prompt=None, con_log=True):
        self.db.execute(
            "insert into session_v2 (id, parent_id, title, directory, time_archived,"
            " time_busy, time_idle, time_created) values (?,?,?,?,?,?,?,?)",
            (sid, "ses_pm", f"dev {ticket}", self.project, None,
             self.now - busy_ms_ago, self.now - idle_ms_ago, self.now - idle_ms_ago))
        self.db.execute("insert into session_message values (?,?,?,?)",
                        (sid, "user", 1, json.dumps({"text": prompt or f"TO: dev {ticket}. Haz {ticket}."})))
        self.db.commit()
        if con_log:
            os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
            with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
                f.write(json.dumps({"session": sid, "pm": pm, "ticket": ticket}) + "\n")

    def launch(self, sid, job, ms_ago):
        tool = {"type": "tool", "name": "shell",
                "state": {"status": "running",
                          "input": {"command": "python3 -m unittest discover -s scripts/tests"},
                          "metadata": {"shellID": job, "pid": 123},
                          "content": [{"type": "text",
                                       "text": f"Command moved to the background (shell ID: {job})."}]}}
        self.db.execute("insert into session_message values (?,?,?,?)",
                        (sid, "assistant", self.now - ms_ago, json.dumps({"content": [tool]})))
        self.db.commit()

    def close(self, sid, job, ms_ago):
        self.db.execute("insert into session_message values (?,?,?,?)",
                        (sid, "synthetic", self.now - ms_ago,
                         json.dumps({"metadata": {"source": "shell", "shellID": job, "jobID": job,
                                                  "state": "completed"}})))
        self.db.commit()

    def avisos(self, pm="PM-x"):
        return [m.text for m in inbox.messages(self.root, pm)]

    def vistos(self):
        # Parsing fuera del test: el archivo puede no existir aún.
        try:
            with open(os.path.join(self.root, ".lanzar", ".aviso-dev")) as f:
                return {line.strip() for line in f if line.strip()}
        except FileNotFoundError:
            return set()

    def detectar(self):
        h = self.h()
        with mock.patch.object(puerto_opencode, "crear", return_value=h):
            return wake.detectar_terminados(self.project, wake.DB)

    def test_respaldo_plugin_apagado_avisa_con_evidencia(self):
        # Sin plugin (sin --reap corriendo): puro SQLite + log, el sweep detecta igual.
        self.dev("ses_fin", ticket="T-1")
        out = self.detectar()
        self.assertEqual(len(out), 1, out)
        texto = self.avisos()[0]
        self.assertIn("T-1 terminó sin entregar", texto)
        self.assertIn("ses_fin", texto)
        self.assertIn("último mensaje", texto)
        self.assertIn("reported: no", texto)
        # Segunda pasada: dedup compartida, sin repetir historial.
        self.historial.clear()
        self.assertEqual(self.detectar(), [])
        self.assertEqual(self.historial, [])
        self.assertEqual(self.avisos().count(texto), 1)

    def test_reap_y_sweep_un_solo_aviso_por_buzon(self):
        # El paso del --reap por el puerto y el respaldo del sweep comparten
        # cursor, candado y dedup: un dev genera un solo aviso entre ambos.
        self.dev("ses_uno", ticket="T-2")
        h = self.h()
        paso_reap = wake_nucleo.detectar_terminados(h, self.root, candidatas={"ses_uno"})
        self.assertEqual(len(paso_reap), 1, paso_reap)
        self.assertEqual(self.detectar(), [])
        textos = [m.text for m in inbox.messages(self.root, "PM-x")]
        self.assertEqual(len([t for t in textos if "ses_uno" in t]), 1, textos)

    def test_candado_en_curso_no_repite_historial(self):
        self.dev("ses_lock", ticket="T-3")
        candado = wake_nucleo._reap_try_lock(self.project)
        try:
            # El respaldo con el candado tomado vuelve sin leer historial.
            self.assertEqual(self.detectar(), [])
            self.assertEqual(self.historial, [])
        finally:
            candado.close()
        self.assertEqual(len(self.detectar()), 1)

    def test_fallo_de_envio_reintentable(self):
        self.dev("ses_retry", ticket="T-4")
        real = inbox.send
        llamadas = []

        def cae(root, to, sender, text, when=None):
            llamadas.append((to, sender))
            raise RuntimeError("buzón caído")

        with mock.patch.object(inbox, "send", cae):
            self.assertEqual(self.detectar(), [])
        self.assertEqual(llamadas, [("PM-x", "lanzador")])
        with open(os.path.join(self.root, ".lanzar", ".aviso-pendiente")) as f:
            self.assertIn("ses_retry", {line.strip() for line in f if line.strip()})
        with mock.patch.object(inbox, "send", real):
            self.assertEqual(len(self.detectar()), 1)
        self.assertEqual(len(self.avisos()), 1)

    def test_vigente_ocupada_y_job_fresco_protegidos(self):
        # Sesión vigente (busy): se conserva, sin avisar ni marcar.
        self.dev("ses_busy", ticket="T-5", idle_ms_ago=30_000, busy_ms_ago=5_000)
        # Job fresco: espera su suite sin avisar ni marcar.
        self.dev("ses_job", ticket="T-6")
        self.launch("ses_job", "sh_fino", 60_000)
        self.assertEqual(self.detectar(), [])
        self.assertEqual(self.avisos(), [])
        vistos = self.vistos()
        self.assertNotIn("ses_busy", vistos)
        self.assertNotIn("ses_job", vistos)
        # Con el job cerrado, el mismo dev sí avisa.
        self.close("ses_job", "sh_fino", 10_000)
        out = self.detectar()
        self.assertEqual(len(out), 1, out)
        self.assertIn("T-6 terminó sin entregar", self.avisos()[0])

    def test_ventana_y_registro_antes_de_historial(self):
        # Propiedad de FILTRO sobre la ruta común: noticia vieja (25 h) y sesión
        # sin registro en el log no provocan lectura de historial.
        self.dev("ses_vieja", ticket="T-7", idle_ms_ago=25 * 3600_000, busy_ms_ago=25 * 3600_000 + 60_000)
        self.dev("ses_ajena", ticket="T-8", con_log=False)
        self.dev("ses_fresca", ticket="T-9")
        out = self.detectar()
        self.assertEqual(len(out), 1, out)
        self.assertIn("ses_fresca", out[0])
        leidos = {sid for _, sid in self.historial}
        self.assertEqual(leidos, {"ses_fresca"}, self.historial)

    def test_cursor_compartido_por_buzon_y_sin_fugas(self):
        self.dev("ses_cur", ticket="T-10")
        self.assertEqual(len(self.detectar()), 1)
        with open(os.path.join(self.project, ".sesiones", "reap-cursor.json")) as f:
            cursor = json.load(f)
        self.assertGreaterEqual(cursor[os.path.abspath(self.root)], self.now - 60_000)
        self.assertNotIn(self.root, barrido.CANDIDATAS_REAP)
        self.assertEqual(self.detectar(), [])

    def test_puerto_falso_detecta_sin_opencode(self):
        # El candado del puerto corre contra el falso, sin base de opencode.
        falso = _cargar_falso()
        h = falso.crear(self.root)
        sid = h.lanzar({"buzon": "PM-x", "rol": "dev", "ticket": "T-11",
                        "directorio": "/tmp/wt-1", "prompt": "haz T-11"})
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": "PM-x", "ticket": "T-11"}) + "\n")
        h.terminar(sid)
        out = wake_nucleo.detectar_terminados(h, self.root, candidatas={sid})
        self.assertEqual(len(out), 1, out)
        self.assertIn("terminó sin entregar", inbox.messages(self.root, "PM-x")[0].text)
        self.assertEqual(wake_nucleo.detectar_terminados(h, self.root, candidatas={sid}), [])


@salta_en_rapido
class TrabajoPendientePuertoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        self.db_path = os.path.join(self.tmp.name, "opencode.db")
        db = sqlite3.connect(self.db_path)
        db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int, data text);")
        db.commit()
        db.close()

    def tearDown(self):
        self.tmp.cleanup()

    def job_msgs(self, sid, job, lanzado_ms, cerrado_ms=None):
        tool = {"type": "tool", "name": "shell",
                "state": {"status": "running",
                          "input": {"command": "make suite"},
                          "metadata": {"shellID": job, "pid": 7},
                          "content": [{"type": "text", "text": f"(shell ID: {job})."}]}}
        db = sqlite3.connect(self.db_path)
        db.execute("insert into session_message values (?,?,?,?)",
                   (sid, "assistant", lanzado_ms, json.dumps({"content": [tool]})))
        if cerrado_ms is not None:
            db.execute("insert into session_message values (?,?,?,?)",
                       (sid, "synthetic", cerrado_ms,
                        json.dumps({"metadata": {"jobID": job, "state": "completed"}})))
        db.commit()
        db.close()

    def test_base_sin_pendiente_observable(self):
        with tempfile.TemporaryDirectory() as root:
            self.assertIsNone(puerto.Harness(root).trabajo_pendiente("s1"))

    def test_todos_los_harness_traen_la_operacion(self):
        with tempfile.TemporaryDirectory() as root:
            for nombre in ("falso", "opencode", "codex", "claude"):
                mod = puerto.cargar(ADAPTERS, nombre)
                h = mod.crear(root) if nombre != "opencode" else mod.crear(
                    root, db_path=self.db_path)
                self.assertTrue(callable(h.trabajo_pendiente), nombre)
                if nombre != "opencode":
                    self.assertIsNone(h.trabajo_pendiente("s1"), nombre)

    def test_opencode_lee_lanzamiento_y_cierre(self):
        h = puerto_opencode.crear(self.root, db_path=self.db_path)
        self.job_msgs("s1", "sh_a", 100, None)
        job, ultima = h.trabajo_pendiente("s1")
        self.assertEqual((job, ultima), ("sh_a", 100))
        self.job_msgs("s2", "sh_b", 100, 200)
        self.assertIsNone(h.trabajo_pendiente("s2"))
        self.assertIsNone(h.trabajo_pendiente("sin-fila"))


@salta_en_rapido
class ContratoRespaldoTest(unittest.TestCase):
    def test_respaldo_entra_por_detectar_terminados(self):
        ruta = os.path.join(ADAPTERS, "opencode", "wake.py")
        tree = ast.parse(open(ruta, encoding="utf-8").read())
        nombres = {n.name for n in ast.walk(tree)
                   if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}
        self.assertIn("detectar_terminados", nombres)
        # Retirada la detección antigua del adapter.
        self.assertNotIn("reap_finished", nombres)
        # Ningún adapter encadena pasos del núcleo: el respaldo entra por el puente.
        for nombre in sorted(os.listdir(ADAPTERS)):
            carpeta = os.path.join(ADAPTERS, nombre)
            if not os.path.isdir(carpeta):
                continue
            for archivo in sorted(os.listdir(carpeta)):
                if not archivo.endswith(".py"):
                    continue
                src = open(os.path.join(carpeta, archivo), encoding="utf-8").read()
                self.assertNotIn("vigilar.avisar_terminados(", src,
                                 f"{nombre}/{archivo}: el sweep respalda por wake_nucleo")
        # El sweep llama ese paso y conserva sus tareas (barrido de PMs).
        sweep = next(n for n in ast.walk(tree)
                     if isinstance(n, ast.FunctionDef) and n.name == "sweep")
        llamadas = ({n.attr for n in ast.walk(sweep) if isinstance(n, ast.Attribute)}
                    | {n.id for n in ast.walk(sweep) if isinstance(n, ast.Name)})
        self.assertIn("detectar_terminados", llamadas)
        self.assertIn("dispatch", llamadas)

    def test_frontera_sin_excepcion_muerta(self):
        spec = importlib.util.spec_from_file_location(
            "frontera_nucleo_cfg",
            os.path.join(SCRIPTS, "tests", "test_frontera_nucleo.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["frontera_nucleo_cfg"] = mod
        spec.loader.exec_module(mod)
        self.assertNotIn(("politica", "adapters/opencode/wake.py", "reap_finished"),
                         set(mod.EXCEPCIONES))


if __name__ == "__main__":
    unittest.main()
