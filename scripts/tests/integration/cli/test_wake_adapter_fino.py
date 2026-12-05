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
import types
import unittest
from unittest import mock

from integracion import salta_en_rapido
from worktree_fixture import lento  # noqa: E402

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
import gate.boundary as frontera  # noqa: E402
import sweep.sweep as barrido  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import cli.wake as wake  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402


puerto_opencode = wake._puerto_mod()

from doble_ficticio import con_controles
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

# Candado global: recorre adapters/ y scripts/; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True


def _cargar_falso():
    spec = importlib.util.spec_from_file_location(
        "puerto_ficticio_fino", os.path.join(ADAPTERS, "ficticio", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


@salta_en_rapido
@lento('sqlite y sesiones reales: adaptador de wake en repos temporales')
class DeteccionComunTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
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
            return wake._detectar_terminados(self.project, wake.DB)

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

    @lento("sqlite real del puerto opencode, como el resto de la clase")
    def test_eof_del_drenador_cita_el_job_fresco_sin_esperarlo(self):
        # FONDO-A-EVENTOS decisión (b): el EOF del drenador no espera la suite
        # (no hay reloj que vuelva a mirar); avisa y cita el job pendiente.
        self.dev("ses_job", ticket="T-6")
        self.launch("ses_job", "sh_fino", 60_000)
        ses = [{"id": "ses_job", "buzon": "PM-x", "ticket": "T-6"}]
        out = wake_nucleo.detectar_terminados(self.h(), self.root, candidatas={"ses_job"},
                                              sesiones=ses, esperar_job=False)
        self.assertEqual(len(out), 1, out)
        self.assertIn("Job sh_fino sin cierre", self.avisos()[0])
        self.assertIn("el dev terminó sin esperarlo", self.avisos()[0])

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
        h = con_controles(falso).crear(self.root)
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
@lento('sqlite y sesiones reales: adaptador de wake en repos temporales')
class TrabajoPendientePuertoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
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
            for nombre in ("ficticio", "opencode", "codex", "claude"):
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
@lento('sqlite y sesiones reales: adaptador de wake en repos temporales')
class ContratoRespaldoTest(unittest.TestCase):
    def test_respaldo_entra_por_detectar_terminados(self):
        ruta = os.path.join(ADAPTERS, "opencode", "wake.py")
        tree = ast.parse(open(ruta, encoding="utf-8").read())
        nombres = {n.name for n in ast.walk(tree)
                   if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}
        self.assertIn("_detectar_terminados", nombres)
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
                     if isinstance(n, ast.FunctionDef) and n.name == "_sweep")
        llamadas = ({n.attr for n in ast.walk(sweep) if isinstance(n, ast.Attribute)}
                    | {n.id for n in ast.walk(sweep) if isinstance(n, ast.Name)})
        self.assertIn("_detectar_terminados", llamadas)
        self.assertIn("_dispatch", llamadas)

    def test_frontera_sin_excepcion_muerta(self):
        # FRONTERA-UNICA: la lista de excepciones pasó a frontera.txt; la
        # aserción se mantiene contra la deuda congelada de la regla R4.
        with open(os.path.join(SCRIPTS, "frontera.txt"), encoding="utf-8") as f:
            deuda = frontera.parse_deuda(f.read())
        self.assertNotIn(("R4", "adapters/opencode/wake.py", "reap_finished"), deuda)


class SuperficieAdapterTest(unittest.TestCase):
    """Rol por construcción: la superficie pública sale del puerto y de la deuda."""

    def test_adapters_no_exponen_politica_nueva(self):
        import messaging.mailbox as inbox  # noqa: F401  (asegura el mismo orden de imports del módulo)
        puerto_src = os.path.join(SCRIPTS, "harness.py")
        permitidas = {"crear", "run", "main"}
        with open(puerto_src, encoding="utf-8") as f:
            arbol = ast.parse(f.read())
        permitidas |= {n.name for n in ast.walk(arbol)
                       if isinstance(n, ast.FunctionDef) and not n.name.startswith("_")}
        with open(os.path.join(SCRIPTS, "frontera.txt"), encoding="utf-8") as f:
            deuda = frontera.parse_deuda(f.read())
        for nombre in sorted(os.listdir(ADAPTERS)):
            carpeta = os.path.join(ADAPTERS, nombre)
            if not os.path.isdir(carpeta):
                continue
            ruta = os.path.join(carpeta, "wake.py")
            if not os.path.isfile(ruta):
                continue
            with open(ruta, encoding="utf-8") as f:
                arbol = ast.parse(f.read())
            publicas = {n.name for n in arbol.body
                        if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
                        and not n.name.startswith("_")}
            declaradas = {det for (reg, path, det) in deuda
                          if reg == "R4" and path == f"adapters/{nombre}/wake.py"}
            extras = publicas - permitidas - declaradas
            self.assertEqual(extras, set(), f"{nombre}/wake.py expone {sorted(extras)}")
            for prohibida in ("sweep_completo", "sweep_kick"):
                self.assertNotIn(prohibida, publicas, f"{nombre}/wake.py: {prohibida}")

    def test_frontera_nucleo_sin_archivo_ni_cadencia_en_adapter(self):
        for nombre in sorted(os.listdir(ADAPTERS)):
            carpeta = os.path.join(ADAPTERS, nombre)
            if not os.path.isdir(carpeta):
                continue
            ruta = os.path.join(carpeta, "wake.py")
            if not os.path.isfile(ruta):
                continue
            with open(ruta, encoding="utf-8") as f:
                src = f.read()
            self.assertNotIn("import archivar", src, f"{nombre}: archivar es del núcleo")
            self.assertNotIn("BARRIDO_MARCA", src, f"{nombre}: la cadencia es del núcleo")
            lineas = src.splitlines()
            for i, linea in enumerate(lineas):
                if "otro reap en curso, se omite este reap" in linea:
                    vecinas = "\n".join(lineas[max(0, i - 3):i + 4])
                    self.assertNotIn("wake_nucleo.log", vecinas,
                                     f"{nombre}: el reap omitido no se anota en .wakes.log")
        for nombre in sorted(os.listdir(os.path.join(SCRIPTS))):
            if not nombre.endswith(".py"):
                continue
            ruta = os.path.join(SCRIPTS, nombre)
            with open(ruta, encoding="utf-8") as f:
                self.assertNotIn("wake.py --sweep", f.read(), ruta)


class BarridoAgnosticoTest(unittest.TestCase):
    """Sin opencode instalado: solo dobles de claude/codex, check y archivo."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = os.path.join(self.tmp.name, "app")
        self.root = os.path.join(self.repo, "inbox")
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(self.root)
        self.checks = []
        self.ciclos = []

    def barrer(self):
        registros = {"PM-c": {"id": "c", "harness": "claude"},
                     "PM-x": {"id": "x", "harness": "codex"}}
        mensaje = types.SimpleNamespace(id="M-1", unread=True)
        parches = [
            mock.patch.object(pm_sessions, "registry", return_value=registros),
            mock.patch.object(inbox, "messages", return_value=[mensaje]),
            mock.patch.object(inbox, "pause", return_value=None),
            mock.patch.object(barrido.harness, "cargar",
                              return_value=types.SimpleNamespace(
                                  crear=lambda _r: object())),
            mock.patch.object(barrido.vigilar, "ciclo",
                              side_effect=lambda h, root, **kw: self.ciclos.append(root)),
            mock.patch.object(inbox, "diagnostico",
                              side_effect=lambda *a, **k: self.checks.append(a[0] if a else k.get("root")) or ([], [])),
            mock.patch.object(barrido.archivar, "archive",
                              return_value=["PM-c: 1 filas leídas a inbox/archivo/"]),
            mock.patch.object(barrido, "_sincronizar_skill", return_value=[]),
            mock.patch.object(barrido, "verificar_harnesses", return_value=[]),
            mock.patch.object(barrido, "_avisar_restos", return_value=[]),
            mock.patch.object(barrido, "_commitear_pendiente", return_value=[]),
            mock.patch.object(barrido, "marcar_barrido"),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        return barrido.barrer(self.repo)

    def test_vigila_y_archiva_sin_opencode(self):
        salidas = self.barrer()
        self.assertEqual(len(self.ciclos), 2)  # una vigilancia por harness
        self.assertEqual(self.checks, [self.root])
        self.assertIn("PM-c: 1 filas leídas a inbox/archivo/", salidas)
        with open(wake_nucleo.log_path(self.root), encoding="utf-8") as f:
            self.assertIn("archivo", f.read())

    def test_archiva_fila_leida_de_hace_mas_de_48h(self):
        import datetime
        viejo = (datetime.datetime.now().astimezone() - datetime.timedelta(days=5)).strftime(inbox.FMT)
        inbox.send(self.root, "PO", "PM-c", "[encargo] viejo", when=viejo)
        inbox.send(self.root, "PO", "PM-c", "[encargo] último")  # el id más alto nunca se mueve
        inbox.ack(self.root, "PO", ["M-1"], when=viejo)
        with (mock.patch.object(inbox, "main", return_value=0),
              mock.patch.object(barrido, "marcar_barrido")):
            salidas = barrido.check_y_archivar(self.repo, self.root)
        self.assertTrue(any("PO: 1 filas leídas" in s for s in salidas), salidas)
        import glob
        self.assertTrue(glob.glob(os.path.join(self.root, "archivo", "PO-*.md")))

    def test_plist_unico_apunta_al_nucleo(self):
        import core.projects as proyectos
        texto = proyectos.texto_plist_fondo(python="/usr/bin/python3", casa=self.tmp.name)
        self.assertIn("relay.py", texto)
        self.assertIn("barrido", texto)
        self.assertIn("--fondo", texto)
        self.assertNotIn("adapters/", texto)

    def test_relay_init_agrega_el_repo_y_reinstala(self):
        import contextlib
        import io
        import core.config as gestion
        import core.projects as proyectos
        import cli.relay as relay
        with (mock.patch.object(gestion, "en_suite", return_value=False),
              mock.patch.object(relay, "instalar", return_value=[]),
              mock.patch.object(proyectos, "instalar_para") as instala,
              contextlib.redirect_stdout(io.StringIO())):
            rc = relay.cmd_init(types.SimpleNamespace(project=self.repo))
        self.assertEqual(rc, 0)
        instala.assert_called_once_with(os.path.realpath(self.repo))


if __name__ == "__main__":
    unittest.main()
