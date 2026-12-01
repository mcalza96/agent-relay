"""Driver Codex EJEC-0E: pruebas deterministas con runner falso.

El CLI legado desaparecio (FRONTERA-CERO-PUERTO): el despertar lo hace el
nucleo por el puerto, y el driver queda como biblioteca privada de harness.py.
"""
import importlib.util
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
import unittest.mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ADAPTERS = os.path.abspath(os.path.join(HERE, "../../adapters"))


def cargar_driver():
    ruta = os.path.join(ADAPTERS, "codex", "cli/wake.py")
    spec = importlib.util.spec_from_file_location("wake_codex", ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["wake_codex"] = mod
    spec.loader.exec_module(mod)
    return mod


wake_codex = cargar_driver()
import wakeup.wake_core as nucleo  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402

codex_mod = puerto.cargar(ADAPTERS, "codex")


class TrioTest(unittest.TestCase):
    def test_puerto_expone_el_contrato(self):
        with tempfile.TemporaryDirectory() as tmp:
            h = codex_mod.crear(tmp, home=tmp)
            for op in ("encontrar", "estado", "enviar"):
                self.assertTrue(callable(getattr(h, op, None)), f"puerto sin {op}")
            self.assertTrue(callable(h.cuota_agotada))

    def test_sin_cli_legado(self):
        import ast
        ruta = os.path.join(ADAPTERS, "codex", "cli/wake.py")
        with open(ruta, encoding="utf-8") as f:
            src = f.read()
        arbol = ast.parse(src)
        publicas = {n.name for n in arbol.body
                    if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
                    and not n.name.startswith("_")}
        self.assertEqual(publicas, set())
        importados = {a.name.split(".")[0] for n in ast.walk(arbol)
                      if isinstance(n, ast.Import) for a in n.names}
        self.assertFalse({"wake_nucleo", "vigilar", "despertar_nucleo", "inbox",
                          "pm_sessions", "umbrales"} & importados)
        self.assertNotIn("--reap", src)
        self.assertFalse(hasattr(wake_codex, "main"))
        self.assertFalse(hasattr(wake_codex, "run"))

    def test_encontrar_sesion_por_registro_unico(self):
        import wakeup.sessions as pm_sessions
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        h = codex_mod.crear(tmp.name, home=tmp.name)
        self.assertIsNone(h.encontrar(tmp.name, "PM-x"))
        with open(os.path.join(tmp.name, pm_sessions.REGISTRY), "w") as f:
            f.write("{mal json")
        self.assertIsNone(h.encontrar(tmp.name, "PM-x"))
        with pm_sessions.locked(tmp.name):
            pm_sessions.save(tmp.name, {"PM-x": {"harness": "codex", "id": "hilo-1"}})
        self.assertEqual(h.encontrar(tmp.name, "PM-x"), "hilo-1")
        self.assertIsNone(h.encontrar(tmp.name, "PM-otro"))

    def test_encontrar_sesion_de_otro_harness_no_vale(self):
        import wakeup.sessions as pm_sessions
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        with pm_sessions.locked(tmp.name):
            pm_sessions.save(tmp.name, {"PM-x": {"harness": "opencode", "id": "ses-1"},
                                        "PM-y": {"harness": "codex", "id": "hilo-9",
                                                 "creating": True}})
        h = codex_mod.crear(tmp.name, home=tmp.name)
        self.assertIsNone(h.encontrar(tmp.name, "PM-x"))
        self.assertIsNone(h.encontrar(tmp.name, "PM-y"))

    def test_ocupada_sin_base_cuenta_libre(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.assertFalse(wake_codex._sesion_ocupada("hilo-x", home=tmp.name))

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
        self.assertTrue(wake_codex._sesion_ocupada("hilo-1", home=tmp.name))
        self.assertFalse(wake_codex._sesion_ocupada("hilo-otro", home=tmp.name))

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
        viejo = 1_700_000_000
        os.utime(rv, (viejo, viejo))
        self.assertFalse(wake_codex._sesion_ocupada("hilo-1", home=tmp.name))

    def test_ocupada_turno_en_curso_con_rollout_plano_cuenta_ocupada(self):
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
        self.assertTrue(wake_codex._sesion_ocupada("hilo-nuevo", home=tmp.name))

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
        self.assertTrue(wake_codex._turno_arranco(tmp.name, "hilo-1", t0, espera_s=0))
        self.assertFalse(wake_codex._turno_arranco(tmp.name, "hilo-otro", t0, espera_s=0))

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
        self.assertTrue(wake_codex._turno_arranco(tmp.name, "hilo-1", t0 - 5, espera_s=0))
        self.assertFalse(wake_codex._turno_arranco(tmp.name, "hilo-viejo", t0 - 5,
                                                   espera_s=0))

    def test_ocupada_inprogress_rancio_cuenta_libre(self):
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
        viejo = 1_700_000_000
        os.utime(rv, (viejo, viejo))
        self.assertFalse(wake_codex._sesion_ocupada("hilo-viejo", home=tmp.name))
        self.assertTrue(wake_codex._sesion_ocupada("hilo-nuevo", home=tmp.name))
        self.assertFalse(wake_codex._sesion_ocupada("hilo-done", home=tmp.name))

    def test_entregar_con_runner_falso(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        import wakeup.sessions as pm_sessions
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
        self.assertTrue(wake_codex._entregar_aviso(
            tmp.name, "PM-x", "hilo-1", "hola", runner=ok,
            registrar=nucleo.registrar))
        cmd, kw = ok.call
        self.assertEqual(cmd, [wake_codex._codex_bin(), "exec", "resume", "hilo-1", "hola",
                               *wake_codex._harness()._sandbox_flags(), "-m",
                               "modelo-del-registro"])
        self.assertNotIn("queue", cmd)
        self.assertTrue(kw["start_new_session"])
        self.assertNotEqual(kw["stdout"], subprocess.PIPE)
        self.assertNotEqual(kw["stderr"], subprocess.PIPE)
        self.assertFalse(wake_codex._entregar_aviso(
            tmp.name, "PM-x", "hilo-1", "hola", runner=R(fails=True),
            registrar=nucleo.registrar))
        with open(os.path.join(tmp.name, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("wake failed for hilo-1", f.read())

    def test_entregar_sesion_inexistente_registra_fallo(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.assertFalse(wake_codex._entregar_aviso(
            tmp.name, "PM-x", "hilo-ausente", "hola",
            runner=lambda *a, **k: self.fail("no debe iniciar"),
            registrar=nucleo.registrar))
        with open(os.path.join(tmp.name, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("wake failed for hilo-ausente", f.read())

    def test_enviar_sesion_ocupada_no_inicia_segundo_turno(self):
        import wakeup.sessions as pm_sessions
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        with pm_sessions.locked(tmp.name):
            pm_sessions.save(tmp.name, {"PM-x": {"harness": "codex", "id": "hilo-1"}})
        lanzamientos = []
        adapter = codex_mod.crear(tmp.name, home=tmp.name,
                                  correr=lambda *a, **k: lanzamientos.append(a))
        harness_mod = codex_mod
        original_wake = harness_mod._wake
        original_ocupada = wake_codex._sesion_ocupada
        harness_mod._wake = lambda: wake_codex
        wake_codex._sesion_ocupada = lambda *a, **k: True
        try:
            with self.assertRaises(puerto.SesionOcupada):
                adapter.enviar("hilo-1", "segundo turno")
        finally:
            harness_mod._wake = original_wake
            wake_codex._sesion_ocupada = original_ocupada
        self.assertEqual(lanzamientos, [])

    def test_entregar_sin_binario_no_rompe(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        antes = wake_codex._codex_bin
        wake_codex._codex_bin = lambda: None
        try:
            self.assertFalse(wake_codex._entregar_aviso(tmp.name, "PM-x", "hilo-1", "hola"))
        finally:
            wake_codex._codex_bin = antes

    # Los cuatro `run` del CLI se sustituyen por el despertar del nucleo por
    # el puerto: misma dedup, misma cola rancia, mismo «sin woke en falso».

    def _prepara(self, tmp, buzon="PM-humo", sid="hilo-1"):
        import wakeup.sessions as pm_sessions
        root = os.path.join(tmp, "inbox")
        os.makedirs(root)
        with pm_sessions.locked(root):
            pm_sessions.save(root, {buzon: {"harness": "codex", "id": sid}})
        inbox.send(root, buzon, "PO", "[encargo] humo")
        return root

    def test_puerto_despierta_una_vez_por_id_nuevo(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = self._prepara(tmp.name)

        class Doble:
            def encontrar(self, _root, _buzon): return "hilo-1"
            def estado(self, _sid): return {"estado": "inactiva", "desde": ""}
            def enviar(self, sid, texto):
                enviados.append((sid, texto))
                return True

        enviados = []
        with unittest.mock.patch.object(despertar, "esperar_arranque", return_value=True):
            despertar.despertar(root, "PM-humo", crear=lambda h, r: Doble())
        self.assertEqual([sid for sid, _ in enviados], ["hilo-1"])
        with open(os.path.join(root, ".wakes.log"), encoding="utf-8") as f:
            self.assertIn("woke hilo-1", f.read())

    def test_puerto_cola_rancia_entrega_sin_esperar(self):
        """COLA-RANCIA: el adapter informa inactiva y el nucleo entrega."""
        import time as _t
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = self._prepara(tmp.name)
        rancio_ms = int(_t.time() * 1000) - 2 * 900 * 1000
        db = sqlite3.connect(os.path.join(root, "queue_1.sqlite"))
        db.execute("create table queued_items (id text primary key, thread_id text,"
                   " payload_json text, queue_order integer, created_at_ms integer,"
                   " updated_at_ms integer)")
        db.execute("insert into queued_items values ('q1','hilo-1','{}',0,?,?)",
                   (rancio_ms, rancio_ms))
        db.commit()
        db.close()
        previo = os.environ.get("CODEX_HOME")
        os.environ["CODEX_HOME"] = root
        self.addCleanup(lambda: os.environ.pop("CODEX_HOME", None) if previo is None
                        else os.environ.__setitem__("CODEX_HOME", previo))
        entregados = []
        original, original_wake = wake_codex._entregar_aviso, codex_mod._wake
        wake_codex._entregar_aviso = lambda *a, **k: entregados.append(a) or True
        codex_mod._wake = lambda: wake_codex
        try:
            with unittest.mock.patch.object(despertar, "esperar_arranque",
                                            return_value=True), \
                    unittest.mock.patch("time.sleep",
                                        side_effect=AssertionError("no debe dormir")):
                despertar.despertar(root, "PM-humo",
                                    crear=lambda h, r: codex_mod.crear(r, home=root))
        finally:
            wake_codex._entregar_aviso = original
            codex_mod._wake = original_wake
        self.assertEqual(len(entregados), 1)

    def test_puerto_sin_arranque_no_escribe_woke_en_falso(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = self._prepara(tmp.name)
        original, original_wake = wake_codex._entregar_aviso, codex_mod._wake
        wake_codex._entregar_aviso = lambda *a, **k: True
        codex_mod._wake = lambda: wake_codex
        try:
            with unittest.mock.patch.object(despertar, "esperar_arranque", return_value=False):
                despertar.despertar(root, "PM-humo",
                                    crear=lambda h, r: codex_mod.crear(r, home=root))
        finally:
            wake_codex._entregar_aviso = original
            codex_mod._wake = original_wake
        with open(os.path.join(root, ".wakes.log"), encoding="utf-8") as f:
            log = f.read()
        self.assertIn("no-arranco hilo-1", log)
        self.assertNotIn("woke hilo-1", log)


if __name__ == "__main__":
    unittest.main()
