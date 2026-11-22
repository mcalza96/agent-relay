"""VIGILANTE-TURNOS (M-721, OK claude M-1): turno dev busy sin tokens se
corta 1 vez con reintento; segundo cuelgue => [bloqueo] sin reintento;
turno con tokens, tool en running o sesión de PM no se tocan."""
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
import umbrales  # noqa: E402
import wake  # noqa: E402
import wake_nucleo


class VigilanteTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        wake.DB = os.path.join(self.tmp.name, "opencode.db")
        self.db = sqlite3.connect(wake.DB)
        self.db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int);"
            "create table session_message (session_id text, type text, time_created int,"
            " time_updated int, data text);")
        self.now = int(time.time() * 1000)
        self.cortes = []
        self.continuas = []

    def tearDown(self):
        self.db.close()
        self.tmp.cleanup()

    def dev(self, sid, ultima_ms_ago, tool=None, pm="PM-ejecutable", ticket="VIG-1",
            busy=True, parent="ses_pm"):
        """Dev busy (o idle) con su último update hace `ultima_ms_ago`."""
        b, i = (self.now, self.now - 1) if busy else (1, 2)
        self.db.execute("insert into session_v2 values (?,?,?, ?,null,?,?)",
                        (sid, parent, f"dev {ticket}", self.project, b, i))
        self.db.execute("insert into session_message values (?,'user',?,?,?)",
                        (sid, self.now - 3_600_000, self.now - 3_600_000,
                         json.dumps({"text": f"TO: dev {ticket}. Haz el fix."})))
        content = [{"type": "tool", "state": {"status": tool, "input": {"command": "sleep 60"}}}] \
            if tool else [{"type": "text", "text": "pensando"}]
        self.db.execute("insert into session_message values (?,'assistant',?,?,?)",
                        (sid, self.now - ultima_ms_ago, self.now - ultima_ms_ago,
                         json.dumps({"content": content})))
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": pm}) + "\n")
        self.db.commit()

    def vigilar(self, **kw):
        kw.setdefault("interrumpir", lambda sid: self.cortes.append(sid) or {"interrupted": True})
        kw.setdefault("continuar", lambda sid, texto: self.continuas.append((sid, texto)))
        return wake.vigilar_turnos(self.project, wake.DB, **kw)

    def log(self):
        try:
            with open(os.path.join(self.root, wake_nucleo.VIGILANTE_LOG), encoding="utf-8") as f:
                return [json.loads(line) for line in f if line.strip()]
        except FileNotFoundError:
            return []

    def avisos(self, pm="PM-ejecutable"):
        return [m.text for m in inbox.messages(self.root, pm)]

    def test_sin_tokens_mas_alla_del_umbral_se_corta_y_reintenta(self):
        self.dev("ses_colgado", 400_000)
        lines = self.vigilar()
        self.assertEqual(self.cortes, ["ses_colgado"])
        self.assertEqual([s for s, _ in self.continuas], ["ses_colgado"])
        self.assertIn("Continúa", self.continuas[0][1])
        self.assertEqual(len(lines), 1)
        self.assertIn("reintento", lines[0])
        entradas = self.log()
        self.assertEqual(len(entradas), 1)
        self.assertEqual(entradas[0]["sid"], "ses_colgado")
        self.assertEqual(entradas[0]["accion"], "corte")
        self.assertGreaterEqual(entradas[0]["sin_tokens_s"], 300)

    def test_segundo_cuelgue_bloquea_sin_reintento(self):
        self.dev("ses_colgado", 400_000)
        self.vigilar()
        lines = self.vigilar()  # sigue colgado tras el reintento
        self.assertEqual(self.cortes, ["ses_colgado"])  # sin segundo corte
        self.assertEqual(len(self.continuas), 1)  # sin segundo reintento
        self.assertEqual(len(lines), 1)
        self.assertIn("bloqueo", lines[0].lower())
        self.assertTrue(any("[bloqueo]" in t and "ses_colgado" in t for t in self.avisos()))
        acciones = [e["accion"] for e in self.log()]
        self.assertEqual(acciones, ["corte", "bloqueo"])

    def test_tercer_barrido_no_repite_el_bloqueo(self):
        self.dev("ses_colgado", 400_000)
        self.vigilar()
        self.vigilar()
        n = len(self.avisos())
        self.assertEqual(self.vigilar(), [])
        self.assertEqual(len(self.avisos()), n)
        self.assertEqual([e["accion"] for e in self.log()], ["corte", "bloqueo"])

    def test_tokens_fluyendo_no_se_toca(self):
        self.dev("ses_activa", 10_000)
        self.assertEqual(self.vigilar(), [])
        self.assertEqual(self.cortes, [])
        self.assertEqual(self.log(), [])

    def test_tool_en_running_no_se_corta(self):
        self.dev("ses_suite", 400_000, tool="running")
        self.assertEqual(self.vigilar(), [])
        self.assertEqual(self.cortes, [])
        self.assertEqual(self.log(), [])

    def test_tool_completada_si_cuenta_como_cuelgue(self):
        self.dev("ses_tool_fin", 400_000, tool="completed")
        self.vigilar()
        self.assertEqual(self.cortes, ["ses_tool_fin"])

    def test_sesion_pm_colgada_no_se_toca(self):
        self.dev("ses_pm", 400_000, parent=None)
        wake.pm_sessions.save(self.root, {"PM-ejecutable": {"id": "ses_pm"}})
        self.assertEqual(self.vigilar(), [])
        self.assertEqual(self.cortes, [])
        self.assertEqual(self.log(), [])

    def test_idle_no_se_toca(self):
        self.dev("ses_fin", 400_000, busy=False)
        self.assertEqual(self.vigilar(), [])
        self.assertEqual(self.cortes, [])

    def test_en_seco_no_corta_ni_registra(self):
        self.dev("ses_colgado", 400_000)
        lines = self.vigilar(en_seco=True)
        self.assertEqual(len(lines), 1)
        self.assertIn("cortaría", lines[0])
        self.assertEqual(self.cortes, [])
        self.assertEqual(self.log(), [])

    def test_umbral_default_300_y_parcial_lo_mueve(self):
        self.assertEqual(umbrales.POR_DEFECTO["dp_turno_sin_tokens_s"], 300)
        self.dev("ses_tibio", 120_000)
        self.assertEqual(self.vigilar(), [])  # 120 s < 300: no se toca
        with open(os.path.join(self.project, "umbrales.json"), "w") as f:
            json.dump({"dp_turno_sin_tokens_s": 60}, f)
        lines = self.vigilar()
        self.assertEqual(self.cortes, ["ses_tibio"])
        self.assertEqual(len(lines), 1)

    def test_sweep_no_llama_a_vigilar_turnos(self):
        """Candado M-242: `vigilar_turnos` corre solo en `--reap` bajo
        `_reap_try_lock`. Si `sweep()` lo llamara de nuevo, un sweep y un
        reap concurrentes verían ambos `previa=None` y duplicarían el
        corte (2 interrupts, 2 reintentos, 2 `corte` en el log)."""
        import ast
        import inspect
        tree = ast.parse(inspect.getsource(wake.sweep))
        llamados = [n.func.attr if isinstance(n.func, ast.Attribute) else n.func.id
                    for n in ast.walk(tree)
                    if isinstance(n, ast.Call) and isinstance(n.func, (ast.Name, ast.Attribute))]
        self.assertNotIn("vigilar_turnos", llamados,
                         "sweep() llama a vigilar_turnos: doble corte con --reap (M-242)")

    def test_reap_corre_vigilar_turnos_bajo_candado(self):
        """La única llamada viva a `vigilar_turnos` es vía `vigilar.ciclo` en el
        bloque `--reap` de `main()`, después de `_reap_try_lock`."""
        import ast
        import inspect
        src = inspect.getsource(wake.main)
        tree = ast.parse(src)
        # `vigilar.ciclo` encadena vigilar_turnos (candado en test_frontera_adapters)
        self.assertIn("vigilar_turnos", inspect.getsource(wake.vigilar.ciclo))
        self.assertIn("vigilar.ciclo", src)
        self.assertIn("_reap_try_lock", src)
        # el ciclo (y con él vigilar_turnos) corre después de tomar el candado
        self.assertLess(src.index("_reap_try_lock"), src.index("vigilar.ciclo"))


if __name__ == "__main__":
    unittest.main()
