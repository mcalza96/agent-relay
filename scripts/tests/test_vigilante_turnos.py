"""VIGILANTE-TURNOS (M-721, OK claude M-1): turno dev busy sin tokens se
corta 1 vez con reintento; segundo cuelgue => [bloqueo] sin reintento;
turno con tokens, tool en running o sesión de PM no se tocan.

Migrado de `wake.vigilar_turnos` a `vigilar.vigilar_turnos` con doble del
puerto (`adapters/falso/harness.py`). Los dos candados estructurales de
`--reap` siguen aquí: prueban el cableado, no la función borrada.
"""
import datetime
import importlib.util
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
sys.path.insert(0, SCRIPTS)
sys.path.insert(0, os.path.join(ADAPTERS, "opencode"))
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402
import vigilar  # noqa: E402
import wake  # noqa: E402
import wake_nucleo  # noqa: E402


def _cargar_falso():
    spec = importlib.util.spec_from_file_location(
        "puerto_falso_vigilante_turnos", os.path.join(ADAPTERS, "falso", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def _iso(ms):
    return datetime.datetime.fromtimestamp(ms / 1000,
                                           tz=datetime.timezone.utc).isoformat(timespec="seconds")


class VigilanteTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(os.path.join(self.project, ".scrum.toml"), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PO", "claude", "PM-x"):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        falso = _cargar_falso()
        self.h = falso.crear(self.root)
        self.base = umbrales.ahora_ms()
        self.cortes = []
        self.continuas = []
        real_interrumpir = self.h.interrumpir
        real_enviar = self.h.enviar

        def interrumpir(sid):
            self.cortes.append(sid)
            return real_interrumpir(sid)

        def enviar(sid, texto):
            self.continuas.append((sid, texto))
            return real_enviar(sid, texto)

        self.h.interrumpir = interrumpir
        self.h.enviar = enviar

    def tearDown(self):
        self.tmp.cleanup()

    def dev(self, tool=None, pm="PM-x", ticket="VIG-1", ocupada=True):
        """Dev lanzado en este buzón, con turno abierto (o idle)."""
        sid = self.h.lanzar({"buzon": pm, "rol": "dev", "ticket": ticket,
                             "padre": None, "directorio": self.project,
                             "prompt": f"haz {ticket}"})
        if ocupada:
            self.h.enviar(sid, "aviso 1")
        if tool:
            self.h.simular_herramienta(sid, tool)
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": pm}) + "\n")
        # el turno de arranque no cuenta como corte ni como reintento
        self.cortes.clear()
        self.continuas.clear()
        return sid

    def vigilar(self, **kw):
        kw.setdefault("ahora_ms", self.base + 400_000)
        return vigilar.vigilar_turnos(self.h, self.root, **kw)

    def log(self):
        try:
            with open(os.path.join(self.root, wake_nucleo.VIGILANTE_LOG), encoding="utf-8") as f:
                return [json.loads(line) for line in f if line.strip()]
        except FileNotFoundError:
            return []

    def avisos(self, pm="PM-x"):
        return [m.text for m in inbox.messages(self.root, pm)]

    def test_sin_tokens_mas_alla_del_umbral_se_corta_y_reintenta(self):
        sid = self.dev()
        lines = self.vigilar()
        self.assertEqual(self.cortes, [sid])
        self.assertEqual([s for s, _ in self.continuas], [sid])
        self.assertIn("Continúa", self.continuas[0][1])
        self.assertEqual(len(lines), 1)
        self.assertIn("reintento", lines[0])
        entradas = self.log()
        self.assertEqual(len(entradas), 1)
        self.assertEqual(entradas[0]["sid"], sid)
        self.assertEqual(entradas[0]["accion"], "corte")
        self.assertGreaterEqual(entradas[0]["sin_tokens_s"], 300)

    def test_segundo_cuelgue_bloquea_sin_reintento(self):
        sid = self.dev()
        self.vigilar()
        lines = self.vigilar(ahora_ms=self.base + 800_000)  # sigue colgado tras el reintento
        self.assertEqual(self.cortes, [sid])  # sin segundo corte
        self.assertEqual(len(self.continuas), 1)  # sin segundo reintento
        self.assertEqual(len(lines), 1)
        self.assertIn("bloqueo", lines[0].lower())
        self.assertTrue(any("[bloqueo]" in t and sid in t for t in self.avisos()))
        acciones = [e["accion"] for e in self.log()]
        self.assertEqual(acciones, ["corte", "bloqueo"])

    def test_tercer_barrido_no_repite_el_bloqueo(self):
        self.dev()
        self.vigilar()
        self.vigilar(ahora_ms=self.base + 800_000)
        n = len(self.avisos())
        self.assertEqual(self.vigilar(ahora_ms=self.base + 900_000), [])
        self.assertEqual(len(self.avisos()), n)
        self.assertEqual([e["accion"] for e in self.log()], ["corte", "bloqueo"])

    def test_tokens_fluyendo_no_se_toca(self):
        self.dev()
        self.assertEqual(self.vigilar(ahora_ms=self.base + 10_000), [])
        self.assertEqual(self.cortes, [])
        self.assertEqual(self.log(), [])

    def test_tool_en_running_no_se_corta(self):
        self.dev(tool="running")
        self.assertEqual(self.vigilar(), [])
        self.assertEqual(self.cortes, [])
        self.assertEqual(self.log(), [])

    def test_tool_completada_si_cuenta_como_cuelgue(self):
        # Sin herramienta en curso manda el reloj del turno: se corta.
        sid = self.dev()
        self.vigilar()
        self.assertEqual(self.cortes, [sid])

    def test_sesion_pm_colgada_no_se_toca(self):
        sid = self.dev()
        pm_sessions.save(self.root, {"PM-x": {"id": sid}})
        self.assertEqual(self.vigilar(), [])
        self.assertEqual(self.cortes, [])
        self.assertEqual(self.log(), [])

    def test_idle_no_se_toca(self):
        self.dev(ocupada=False)
        self.assertEqual(self.vigilar(), [])
        self.assertEqual(self.cortes, [])

    def test_en_seco_no_corta_ni_registra(self):
        self.dev()
        lines = self.vigilar(en_seco=True)
        self.assertEqual(len(lines), 1)
        self.assertIn("cortaría", lines[0])
        self.assertEqual(self.cortes, [])
        self.assertEqual(self.log(), [])

    def test_umbral_default_300_y_parcial_lo_mueve(self):
        self.assertEqual(umbrales.POR_DEFECTO["dp_turno_sin_tokens_s"], 300)
        sid = self.dev()
        self.assertEqual(self.vigilar(ahora_ms=self.base + 120_000), [])
        with open(os.path.join(self.project, "umbrales.json"), "w") as f:
            json.dump({"dp_turno_sin_tokens_s": 60}, f)
        lines = self.vigilar(ahora_ms=self.base + 120_000)
        self.assertEqual(self.cortes, [sid])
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
        import inspect
        src = inspect.getsource(wake.main)
        # `vigilar.ciclo` encadena vigilar_turnos (candado en test_frontera_adapters)
        self.assertIn("vigilar_turnos", inspect.getsource(wake.vigilar.ciclo))
        self.assertIn("vigilar.ciclo", src)
        self.assertIn("_reap_try_lock", src)
        # el ciclo (y con él vigilar_turnos) corre después de tomar el candado
        self.assertLess(src.index("_reap_try_lock"), src.index("vigilar.ciclo"))


if __name__ == "__main__":
    unittest.main()
