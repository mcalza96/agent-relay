"""Driver Codex EJEC-0E: pruebas deterministas con runner falso."""
import importlib.util
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest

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
        import time as _t
        ahora_ms = int(_t.time() * 1000)
        db = sqlite3.connect(os.path.join(tmp.name, "queue_1.sqlite"))
        db.execute("create table queued_items (id text primary key, thread_id text,"
                   " payload_json text, queue_order integer, created_at_ms integer,"
                   " updated_at_ms integer)")
        db.execute("insert into queued_items values ('q1','hilo-1','{}',0,?,?)",
                   (ahora_ms, ahora_ms))
        db.execute("insert into queued_items values ('q2','hilo-viejo','{}',0,1,1)")
        db.commit()
        db.close()
        self.assertTrue(wake_codex.sesion_ocupada("hilo-1", home=tmp.name))
        self.assertFalse(wake_codex.sesion_ocupada("hilo-otro", home=tmp.name))

    def test_ocupada_cola_rancia_sin_turno_cuenta_libre(self):
        """COLA-RANCIA: item viejo, sin turno en curso y rollout sin novedad."""
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        import time as _t
        rancio_ms = int(_t.time() * 1000) - 2 * 900 * 1000
        db = sqlite3.connect(os.path.join(tmp.name, "queue_1.sqlite"))
        db.execute("create table queued_items (id text primary key, thread_id text,"
                   " payload_json text, queue_order integer, created_at_ms integer,"
                   " updated_at_ms integer)")
        db.execute("insert into queued_items values ('q1','hilo-1','{}',0,?,?)",
                   (rancio_ms, rancio_ms))
        db.commit()
        db.close()
        db = sqlite3.connect(os.path.join(tmp.name, "thread_history_1.sqlite"))
        db.execute("create table thread_turns (thread_id text, turn_id text,"
                   " rollout_ordinal integer, status text, started_at integer,"
                   " completed_at integer)")
        db.execute("insert into thread_turns values ('hilo-1','t1',231,'turn_aborted',"
                   "1795267755,1795267755)")
        db.commit()
        db.close()
        viejos = os.path.join(tmp.name, "sessions", "2026", "11", "21")
        os.makedirs(viejos)
        rv = os.path.join(viejos, "rollout-2026-11-21T10-23-50-hilo-1.jsonl")
        with open(rv, "w") as f:
            f.write('{"type":"turn_aborted"}\n')
        viejo = 1_700_000_000  # muy fuera de la ventana de frescura
        os.utime(rv, (viejo, viejo))
        self.assertFalse(wake_codex.sesion_ocupada("hilo-1", home=tmp.name))

    def test_ocupada_turno_en_curso_con_rollout_plano_cuenta_ocupada(self):
        """inProgress con rollout `.jsonl` reciente (codex ya no comprime)."""
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        db = sqlite3.connect(os.path.join(tmp.name, "thread_history_1.sqlite"))
        db.execute("create table thread_turns (thread_id text, turn_id text,"
                   " rollout_ordinal integer, status text)")
        db.execute("insert into thread_turns values ('hilo-nuevo','t2',1,'inProgress')")
        db.commit()
        db.close()
        nuevos = os.path.join(tmp.name, "sessions", "2026", "11", "23")
        os.makedirs(nuevos)
        rn = os.path.join(nuevos, "rollout-2026-11-23T20-00-00-hilo-nuevo.jsonl")
        with open(rn, "w") as f:
            f.write("x")
        self.assertTrue(wake_codex.sesion_ocupada("hilo-nuevo", home=tmp.name))

    def test_turno_arranco_con_rollout_nuevo(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        d = os.path.join(tmp.name, "sessions", "2026", "11", "23")
        os.makedirs(d)
        import time as _t
        t0 = _t.time()
        rn = os.path.join(d, "rollout-2026-11-23T20-00-00-hilo-1.jsonl")
        with open(rn, "w") as f:
            f.write("x")
        self.assertTrue(wake_codex.turno_arranco(tmp.name, "hilo-1", t0, espera_s=0))
        self.assertFalse(wake_codex.turno_arranco(tmp.name, "hilo-otro", t0, espera_s=0))

    def test_turno_arranco_con_fila_nueva_en_historial(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        import time as _t
        t0 = int(_t.time())
        db = sqlite3.connect(os.path.join(tmp.name, "thread_history_1.sqlite"))
        db.execute("create table thread_turns (thread_id text, turn_id text,"
                   " rollout_ordinal integer, status text, started_at integer,"
                   " completed_at integer)")
        db.execute("insert into thread_turns values ('hilo-1','t9',402,'completed',?,?)",
                   (t0, t0))
        db.execute("insert into thread_turns values ('hilo-viejo','t1',1,'completed',?,?)",
                   (t0 - 3600, t0 - 3600))
        db.commit()
        db.close()
        self.assertTrue(wake_codex.turno_arranco(tmp.name, "hilo-1", t0 - 5, espera_s=0))
        self.assertFalse(wake_codex.turno_arranco(tmp.name, "hilo-viejo", t0 - 5,
                                                   espera_s=0))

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

    def test_entregar_con_runner_falso(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        import pm_sessions
        with pm_sessions.locked(tmp.name):
            pm_sessions.save(tmp.name, {"PM-x": {"harness": "codex", "id": "hilo-1",
                                                  "modelo": "modelo-del-registro"}})

        class R:
            def __init__(self, fails=False):
                self.fails = fails
                self.call = None

            def __call__(self, cmd, **kw):
                self.call = (cmd, kw)
                if self.fails:
                    raise OSError("spawn failed")

        previo = os.environ.get("CODEX_HOME")
        os.environ["CODEX_HOME"] = tmp.name
        self.addCleanup(lambda: os.environ.pop("CODEX_HOME", None) if previo is None
                        else os.environ.__setitem__("CODEX_HOME", previo))
        ok = R()
        self.assertTrue(wake_codex.entregar_aviso(tmp.name, "PM-x", "hilo-1", "hola", runner=ok))
        cmd, kw = ok.call
        self.assertEqual(cmd, [wake_codex.codex_bin(), "exec", "resume", "hilo-1", "hola",
                               *wake_codex._harness().sandbox_flags(), "-m",
                               "modelo-del-registro"])
        self.assertNotIn("queue", cmd)
        self.assertTrue(kw["start_new_session"])
        self.assertNotEqual(kw["stdout"], subprocess.PIPE)
        self.assertNotEqual(kw["stderr"], subprocess.PIPE)
        self.assertFalse(wake_codex.entregar_aviso(tmp.name, "PM-x", "hilo-1", "hola",
                                                   runner=R(fails=True)))
        with open(os.path.join(tmp.name, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("wake failed for hilo-1", f.read())

    def test_entregar_sesion_inexistente_registra_fallo(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.assertFalse(wake_codex.entregar_aviso(tmp.name, "PM-x", "hilo-ausente", "hola",
                                                   runner=lambda *a, **k: self.fail("no debe iniciar")))
        with open(os.path.join(tmp.name, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("wake failed for hilo-ausente", f.read())

    def test_enviar_sesion_ocupada_no_inicia_segundo_turno(self):
        import pm_sessions
        import harness
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        with pm_sessions.locked(tmp.name):
            pm_sessions.save(tmp.name, {"PM-x": {"harness": "codex", "id": "hilo-1"}})
        lanzamientos = []
        adapter = wake_codex._harness().crear(tmp.name, home=tmp.name,
                                               correr=lambda *a, **k: lanzamientos.append(a))
        harness_mod = wake_codex._harness()
        original_wake = harness_mod._wake
        original_ocupada = wake_codex.sesion_ocupada
        harness_mod._wake = lambda: wake_codex
        wake_codex.sesion_ocupada = lambda *a, **k: True
        try:
            with self.assertRaises(harness.SesionOcupada):
                adapter.enviar("hilo-1", "segundo turno")
        finally:
            harness_mod._wake = original_wake
            wake_codex.sesion_ocupada = original_ocupada
        self.assertEqual(lanzamientos, [])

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
        antes_e, antes_o, antes_a = (wake_codex.entregar_aviso, wake_codex.sesion_ocupada,
                                     wake_codex.turno_arranco)
        wake_codex.entregar_aviso = lambda r, p, s, t: entregados.append((s, t)) or True
        wake_codex.sesion_ocupada = lambda sid, home=None, frescura_s=None: False
        wake_codex.turno_arranco = lambda *a, **k: True
        try:
            primera = wake_codex.run(root, "PM-humo", wait=0, poll=0)
        finally:
            (wake_codex.entregar_aviso, wake_codex.sesion_ocupada,
             wake_codex.turno_arranco) = antes_e, antes_o, antes_a
        self.assertEqual(len(entregados), 1)
        self.assertEqual(entregados[0][0], "hilo-1")
        with open(os.path.join(root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("woke hilo-1", f.read())
        self.assertIn("nothing new unread", primera)

    def test_run_cola_rancia_entrega_sin_esperar_espera_larga(self):
        """COLA-RANCIA: item viejo no bloquea; run entrega sin dormir codex_wait_s."""
        import time as _t
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = os.path.join(tmp.name, "inbox")
        os.makedirs(root)
        import pm_sessions
        with pm_sessions.locked(root):
            pm_sessions.save(root, {"PM-humo": {"harness": "codex", "id": "hilo-1"}})
        inbox.send(root, "PM-humo", "PO", "[encargo] humo")
        rancio_ms = int(_t.time() * 1000) - 2 * 900 * 1000
        db = sqlite3.connect(os.path.join(tmp.name, "queue_1.sqlite"))
        db.execute("create table queued_items (id text primary key, thread_id text,"
                   " payload_json text, queue_order integer, created_at_ms integer,"
                   " updated_at_ms integer)")
        db.execute("insert into queued_items values ('q1','hilo-1','{}',0,?,?)",
                   (rancio_ms, rancio_ms))
        db.commit()
        db.close()
        previo = os.environ.get("CODEX_HOME")
        os.environ["CODEX_HOME"] = tmp.name
        self.addCleanup(lambda: os.environ.pop("CODEX_HOME", None) if previo is None
                        else os.environ.__setitem__("CODEX_HOME", previo))
        entregados = []
        antes_e, antes_a = wake_codex.entregar_aviso, wake_codex.turno_arranco
        wake_codex.entregar_aviso = lambda r, p, s, t: entregados.append((s, t)) or True
        wake_codex.turno_arranco = lambda *a, **k: True
        try:
            import unittest.mock as _mock
            with _mock.patch("time.sleep",
                             side_effect=AssertionError("no debe dormir ante cola rancia")):
                resultado = wake_codex.run(root, "PM-humo", wait=1800, poll=60)
        finally:
            wake_codex.entregar_aviso, wake_codex.turno_arranco = antes_e, antes_a
        self.assertEqual(len(entregados), 1)
        self.assertIn("nothing new unread", resultado)

    def test_run_sin_arranque_un_solo_intento_sin_woke_en_falso(self):
        """COLA-RANCIA (rework b): runner que no produce turno -> un solo intento y nunca «woke»."""
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = os.path.join(tmp.name, "inbox")
        os.makedirs(root)
        import pm_sessions
        with pm_sessions.locked(root):
            pm_sessions.save(root, {"PM-humo": {"harness": "codex", "id": "hilo-1"}})
        inbox.send(root, "PM-humo", "PO", "[encargo] humo")
        llamadas = []
        antes_e, antes_o, antes_a = (wake_codex.entregar_aviso, wake_codex.sesion_ocupada,
                                     wake_codex.turno_arranco)
        wake_codex.entregar_aviso = lambda *a, **k: llamadas.append(a) or True
        wake_codex.sesion_ocupada = lambda *a, **k: False
        wake_codex.turno_arranco = lambda *a, **k: False
        try:
            resultado = wake_codex.run(root, "PM-humo", wait=0, poll=0)
        finally:
            (wake_codex.entregar_aviso, wake_codex.sesion_ocupada,
             wake_codex.turno_arranco) = antes_e, antes_o, antes_a
        self.assertEqual(len(llamadas), 1)  # un solo intento, sin reintento
        self.assertEqual(resultado, "wake not sent; mail remains unread")
        with open(os.path.join(root, ".wakes.log"), encoding="utf-8") as f:
            log = f.read()
        self.assertIn("wake not started for hilo-1", log)
        self.assertNotIn("retrying", log)
        self.assertNotIn("woke hilo-1", log)

    def test_run_registra_wake_not_sent_si_no_arranca(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = os.path.join(tmp.name, "inbox")
        os.makedirs(root)
        import pm_sessions
        with pm_sessions.locked(root):
            pm_sessions.save(root, {"PM-humo": {"harness": "codex", "id": "hilo-1"}})
        inbox.send(root, "PM-humo", "PO", "[encargo] encargo")
        antes_e, antes_o = wake_codex.entregar_aviso, wake_codex.sesion_ocupada
        wake_codex.entregar_aviso = lambda *args, **kwargs: False
        wake_codex.sesion_ocupada = lambda *args, **kwargs: False
        try:
            resultado = wake_codex.run(root, "PM-humo", wait=0, poll=0)
        finally:
            wake_codex.entregar_aviso, wake_codex.sesion_ocupada = antes_e, antes_o
        self.assertEqual(resultado, "wake not sent; mail remains unread")
        with open(os.path.join(root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("wake not started", f.read())


if __name__ == "__main__":
    unittest.main()
