"""Driver Codex EJEC-0E: trio + humo con sesion desechable.

Determinista sin binario (runner falso, CODEX_HOME temporal); el humo usa el
binario real contra un CODEX_HOME aislado con sesion sintetizada: sin costo,
sin sesiones reales, sin turnos interactivos.
"""
import importlib.util
import json
import os
import shutil
import sqlite3
import sys
import tempfile
import unittest
from integracion import salta_en_rapido

HERE = os.path.dirname(__file__)


def cargar_driver():
    ruta = os.path.abspath(os.path.join(HERE, "../../adapters/codex/wake.py"))
    spec = importlib.util.spec_from_file_location("wake_codex", ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["wake_codex"] = mod
    spec.loader.exec_module(mod)
    return mod


wake_codex = cargar_driver()
sys.path.insert(0, os.path.join(HERE, ".."))
import inbox  # noqa: E402


class TrioTest(unittest.TestCase):
    def test_expone_las_tres_operaciones_y_aviso_del_nucleo(self):
        import despertar_nucleo as nucleo
        for op in ("encontrar_sesion", "sesion_ocupada", "entregar_aviso"):
            self.assertTrue(callable(getattr(wake_codex, op, None)), f"driver sin {op}")
        self.assertIs(wake_codex.TEXT, nucleo.AVISO)

    def test_encontrar_sesion_por_registro_unico(self):
        import pm_sessions
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.assertIsNone(wake_codex.encontrar_sesion(tmp.name, "PM-x"))
        with open(os.path.join(tmp.name, pm_sessions.REGISTRY), "w") as f:
            f.write("{mal json")
        self.assertIsNone(wake_codex.encontrar_sesion(tmp.name, "PM-x"))
        with pm_sessions.locked(tmp.name):
            pm_sessions.save(tmp.name, {"PM-x": {"harness": "codex", "id": "hilo-1"}})
        self.assertEqual(wake_codex.encontrar_sesion(tmp.name, "PM-x"), "hilo-1")
        self.assertIsNone(wake_codex.encontrar_sesion(tmp.name, "PM-otro"))

    def test_encontrar_sesion_de_otro_harness_no_vale(self):
        import pm_sessions
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        with pm_sessions.locked(tmp.name):
            pm_sessions.save(tmp.name, {"PM-x": {"harness": "opencode", "id": "ses-1"},
                                        "PM-y": {"harness": "codex", "id": "hilo-9",
                                                 "creating": True}})
        self.assertIsNone(wake_codex.encontrar_sesion(tmp.name, "PM-x"))
        self.assertIsNone(wake_codex.encontrar_sesion(tmp.name, "PM-y"))

    def test_ocupada_sin_base_cuenta_libre(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.assertFalse(wake_codex.sesion_ocupada("hilo-x", home=tmp.name))

    def test_ocupada_cola_pendiente(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        db = sqlite3.connect(os.path.join(tmp.name, "queue_1.sqlite"))
        db.execute("create table queued_items (id text primary key, thread_id text,"
                   " payload_json text, queue_order integer, created_at_ms integer,"
                   " updated_at_ms integer)")
        db.execute("insert into queued_items values ('q1','hilo-1','{}',0,1,1)")
        db.commit()
        db.close()
        self.assertTrue(wake_codex.sesion_ocupada("hilo-1", home=tmp.name))
        self.assertFalse(wake_codex.sesion_ocupada("hilo-otro", home=tmp.name))

    def test_ocupada_inprogress_rancio_cuenta_libre(self):
        """El inProgress solo va rancio (2026-11-18: el unico es de abril)."""
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        db = sqlite3.connect(os.path.join(tmp.name, "thread_history_1.sqlite"))
        db.execute("create table thread_turns (thread_id text, turn_id text,"
                   " rollout_ordinal integer, status text)")
        db.execute("insert into thread_turns values ('hilo-viejo','t1',1,'inProgress')")
        db.execute("insert into thread_turns values ('hilo-nuevo','t2',1,'inProgress')")
        db.execute("insert into thread_turns values ('hilo-done','t3',1,'completed')")
        db.commit()
        db.close()
        viejos = os.path.join(tmp.name, "sessions", "2026", "04", "01")
        nuevos = os.path.join(tmp.name, "sessions", "2026", "11", "18")
        os.makedirs(viejos)
        os.makedirs(nuevos)
        rv = os.path.join(viejos, "rollout-2026-04-01T00-00-00-hilo-viejo.jsonl.zst")
        rn = os.path.join(nuevos, "rollout-2026-11-18T00-00-00-hilo-nuevo.jsonl.zst")
        with open(rv, "w") as f:
            f.write("x")
        with open(rn, "w") as f:
            f.write("x")
        viejo = 1_700_000_000  # 2023-11-14: muy fuera de la ventana de frescura
        os.utime(rv, (viejo, viejo))
        self.assertFalse(wake_codex.sesion_ocupada("hilo-viejo", home=tmp.name))
        self.assertTrue(wake_codex.sesion_ocupada("hilo-nuevo", home=tmp.name))
        self.assertFalse(wake_codex.sesion_ocupada("hilo-done", home=tmp.name))

    def test_rollout_sin_compresion_cuenta_como_actividad(self):
        with tempfile.TemporaryDirectory() as home:
            carpeta = os.path.join(home, "sessions", "2026", "11", "20")
            os.makedirs(carpeta)
            ruta = os.path.join(carpeta, "rollout-2026-11-20T15-00-00-hilo-activo.jsonl")
            with open(ruta, "w", encoding="utf-8") as f:
                f.write("{}\n")
            os.utime(ruta, (1000, 1000))
            self.assertTrue(wake_codex._rollout_reciente(home, "hilo-activo", ahora=1001))

    def test_entregar_con_runner_falso(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)

        class R:
            def __init__(self, rc):
                self.rc = rc
                self.vistos = []

            def __call__(self, cmd, **kw):
                self.vistos.append(cmd)
                return type("R", (), {"returncode": self.rc, "stdout": "", "stderr": "boom"})()

        ok = R(0)
        self.assertTrue(wake_codex.entregar_aviso(tmp.name, "PM-x", "hilo-1", "hola", runner=ok))
        self.assertEqual(ok.vistos[0][:4], [wake_codex.codex_bin(), "queue", "--thread", "hilo-1"])
        self.assertIn("--resume", ok.vistos[0])
        self.assertFalse(wake_codex.entregar_aviso(tmp.name, "PM-x", "hilo-1", "hola", runner=R(1)))
        with open(os.path.join(tmp.name, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("wake failed for hilo-1", f.read())

    def test_entregar_sin_binario_no_rompe(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        antes = wake_codex.codex_bin
        wake_codex.codex_bin = lambda: None
        try:
            self.assertFalse(wake_codex.entregar_aviso(tmp.name, "PM-x", "hilo-1", "hola"))
        finally:
            wake_codex.codex_bin = antes

    def test_run_despierta_una_vez_por_id_nuevo(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = os.path.join(tmp.name, "inbox")
        os.makedirs(root)
        import pm_sessions
        with pm_sessions.locked(root):
            pm_sessions.save(root, {"PM-humo": {"harness": "codex", "id": "hilo-1"}})
        inbox.send(root, "PM-humo", "PO", "[encargo] humo")
        entregados = []
        antes_e, antes_o = wake_codex.entregar_aviso, wake_codex.sesion_ocupada
        wake_codex.entregar_aviso = lambda r, p, s, t: entregados.append((s, t)) or True
        wake_codex.sesion_ocupada = lambda sid, home=None, frescura_s=None: False
        try:
            primera = wake_codex.run(root, "PM-humo", wait=0, poll=0)
        finally:
            wake_codex.entregar_aviso, wake_codex.sesion_ocupada = antes_e, antes_o
        self.assertEqual(len(entregados), 1)
        self.assertEqual(entregados[0][0], "hilo-1")
        with open(os.path.join(root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("woke hilo-1", f.read())
        self.assertIn("nothing new unread", primera)


@salta_en_rapido
class HumoCodexTest(unittest.TestCase):
    """Humo EJEC-0E con el binario real y sesion desechable sintetizada.

    CODEX_HOME aislado, sin auth, sin costo, sin sesiones reales: la sesion es
    un rollout sintetico minimo que el thread-store acepta (verificado
    2026-11-18 en esta maquina).
    """
    HILO = "12345678-1234-4234-8234-123456789abc"

    @classmethod
    def setUpClass(cls):
        cls.binario = wake_codex.codex_bin()
        if cls.binario is None:
            raise unittest.SkipTest("sin binario codex en esta maquina")
        try:
            import compression.zstd as zstd
        except ImportError:
            raise unittest.SkipTest("sin compression.zstd en este python")
        cls.tmp = tempfile.TemporaryDirectory()
        home = cls.tmp.name
        os.environ["CODEX_HOME"] = home
        base = os.path.join(home, "sessions", "2026", "11", "18")
        os.makedirs(base)
        meta = {"timestamp": "2026-11-18T00:00:00.000Z", "ordinal": 0,
                "type": "session_meta",
                "payload": {"session_id": cls.HILO, "id": cls.HILO,
                            "timestamp": "2026-11-18T00:00:00.000Z",
                            "cwd": "/tmp", "originator": "humo-EJEC-0E",
                            "cli_version": "0.169.0", "source": "cli",
                            "model_provider": "openai",
                            "base_instructions": {"text": "humo EJEC-0E desechable"},
                            "history_mode": "paginated"}}
        with open(os.path.join(base, f"rollout-2026-11-18T00-00-00-{cls.HILO}.jsonl.zst"),
                  "wb") as f:
            f.write(zstd.compress((json.dumps(meta) + "\n").encode()))
        with open(os.path.join(home, "session_index.jsonl"), "w") as f:
            f.write(json.dumps({"id": cls.HILO, "thread_name": "humo EJEC-0E desechable",
                                "updated_at": "2026-11-18T00:00:00Z"}) + "\n")
        cls.root = os.path.join(home, "inbox")
        os.makedirs(cls.root)

    @classmethod
    def tearDownClass(cls):
        os.environ.pop("CODEX_HOME", None)
        cls.tmp.cleanup()

    def test_humo_cola_a_sesion_desechable(self):
        ok = wake_codex.entregar_aviso(self.root, "PM-humo", self.HILO, "humo EJEC-0E")
        self.assertTrue(ok, "la cola nativa debe aceptar el aviso en sesion inactiva")
        db = sqlite3.connect(os.path.join(os.environ["CODEX_HOME"], "queue_1.sqlite"))
        try:
            filas = db.execute("select payload_json from queued_items where thread_id = ?",
                               (self.HILO,)).fetchall()
        finally:
            db.close()
        self.assertTrue(filas, "el aviso debe quedar en queued_items")
        self.assertIn("humo EJEC-0E", filas[0][0])
        # Con la cola pendiente, la sesion cuenta ocupada.
        self.assertTrue(wake_codex.sesion_ocupada(self.HILO))

    def test_humo_sesion_desconocida_no_rompe(self):
        self.assertFalse(wake_codex.entregar_aviso(self.root, "PM-humo", "hilo-que-no-existe",
                                                   "humo EJEC-0E"))
        with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("wake failed for hilo-que-no-existe", f.read())


if __name__ == "__main__":
    unittest.main()
