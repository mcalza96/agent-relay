"""IDENTIDAD-POR-ANCESTRO: candados 1-8, con dobles del puerto y del árbol.

Una variable de entorno heredada no acredita identidad: el ancestro manda.
Ningún test lanza un proceso real: el `ps` es una tabla inyectada, el
`service restart` y el `Popen` del dev son dobles.
"""
import contextlib
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import types
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
import harness as puerto  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
import wakeup.fresh_service as servicio_fresco  # noqa: E402

CANDADO_GLOBAL = True
ADAPTERS = str(Path(__file__).resolve().parents[2] / "adapters")
VARS = ("CLAUDE_CODE_SESSION_ID", "OPENCODE_SESSION_ID", "CODEX_THREAD_ID",
        "FICTICIO_SESSION_ID")
YO = 54416
TABLA_SERVE = {1: (0, "init"),
               76010: (1, "/Users/x/.opencode/bin/opencode-real serve --service"),
               54416: (76010, "python3 firma")}
TABLA_CLAUDE = {1: (0, "init"), 200: (1, "/usr/local/bin/claude --resume 59e9d8b2"),
                54416: (200, "python3 firma")}
TABLA_CODEX = {1: (0, "init"), 300: (1, "codex exec --json"),
               54416: (300, "python3 firma")}
TABLA_SIN_ANCESTRO = {1: (0, "init"), 54416: (1, "python3 firma")}


@contextlib.contextmanager
def entorno_limpio():
    """Sin variables de sesión: lo que vea el doble sale del `patch.dict`."""
    previos = {k: os.environ.get(k) for k in VARS}
    for k in VARS:
        os.environ.pop(k, None)
    try:
        yield
    finally:
        for k, v in previos.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v


@contextlib.contextmanager
def adapters_dobles(mods):
    """Descubrimiento y carga del puerto reemplazados por los dobles dados."""
    with patch("harness.adaptadores", return_value=list(mods)), \
            patch("harness.cargar", side_effect=lambda _, nombre: mods[nombre]):
        yield


def doble_adapter(nombre, variable, ejecutable=None, tabla=None, con_proceso=True):
    """Afirma la identidad de su variable y confirma por el árbol inyectado."""
    mod = types.SimpleNamespace()
    mod.VARIABLES_SESION = (variable,)

    def sesion_actual():
        sid = (os.environ.get(variable) or "").strip()
        return (nombre, sid) if sid else None

    mod.sesion_actual = sesion_actual
    if con_proceso:
        def proceso_sesion(**kw):
            return puerto.proceso_por_ejecutable(
                frozenset({ejecutable}), tabla=tabla, yo=YO)
        mod.proceso_sesion = proceso_sesion
    return mod


class AncestroMandaTest(unittest.TestCase):
    def test_candado_1_el_ancestro_opencode_gana_al_claude_heredado(self):
        mods = {
            "claude": doble_adapter("claude", "CLAUDE_CODE_SESSION_ID",
                                    "claude", TABLA_SERVE),
            "opencode": doble_adapter("opencode", "OPENCODE_SESSION_ID",
                                      "opencode-real", TABLA_SERVE),
        }
        with entorno_limpio(), patch.dict(os.environ, {
                "CLAUDE_CODE_SESSION_ID": "dc6db60c",
                "OPENCODE_SESSION_ID": "ses_pm"}), adapters_dobles(mods):
            self.assertEqual(puerto.sesion_actual(), ("opencode", "ses_pm"))

    def test_candado_2_sin_ancestro_no_hay_identidad(self):
        mods = {"claude": doble_adapter("claude", "CLAUDE_CODE_SESSION_ID",
                                       "claude", TABLA_SIN_ANCESTRO)}
        with entorno_limpio(), patch.dict(os.environ, {
                "CLAUDE_CODE_SESSION_ID": "dc6db60c"}), adapters_dobles(mods):
            self.assertIsNone(puerto.sesion_actual())

    def test_candado_2_adapter_sin_proceso_sesion_no_confirma(self):
        mods = {"ficticio": doble_adapter("ficticio", "FICTICIO_SESSION_ID",
                                         con_proceso=False)}
        with entorno_limpio(), patch.dict(os.environ, {
                "FICTICIO_SESSION_ID": "ses-x"}), adapters_dobles(mods):
            self.assertIsNone(puerto.sesion_actual())

    def test_candado_2b_el_caso_legitimo_sigue_dando_identidad(self):
        casos = (("claude", "CLAUDE_CODE_SESSION_ID", "claude", TABLA_CLAUDE),
                 ("codex", "CODEX_THREAD_ID", "codex", TABLA_CODEX))
        for nombre, var, ejecutable, tabla in casos:
            with self.subTest(adapter=nombre), entorno_limpio(), \
                    patch.dict(os.environ, {var: "ses-" + nombre}), \
                    adapters_dobles({nombre: doble_adapter(
                        nombre, var, ejecutable, tabla)}):
                self.assertEqual(puerto.sesion_actual(),
                                 (nombre, "ses-" + nombre))


class EntornoLimpioTest(unittest.TestCase):
    def test_candado_c_el_servicio_no_hereda_las_variables_ajenas(self):
        real = puerto.cargar(ADAPTERS, "opencode")
        visto = {}

        def ejecutar(cmd, env):
            visto["cmd"], visto["env"] = cmd, dict(env)
            return 0, ""

        def reiniciar(**kw):
            return real._servicio_reiniciar(
                ejecutar=ejecutar, binario="/fake/opencode", **kw)

        modulo = types.SimpleNamespace(
            servicio=lambda tabla=None: (4242, ["/fake/inbox.js"]),
            reiniciar_servicio=reiniciar)
        h = types.SimpleNamespace(activas=lambda root, entradas: [])
        with tempfile.TemporaryDirectory() as tmp:
            casa, root = os.path.join(tmp, "casa"), os.path.join(tmp, "inbox")
            os.makedirs(casa)
            os.makedirs(root)

            def pasar(contenido):
                return servicio_fresco.revision_servicio(
                    root, "opencode", modulo, h, tabla=[
                        "4242 1 opencode-real serve --service"],
                    leer=lambda ruta: contenido, entradas=[],
                    registrar=lambda *a: None, casa=casa)

            with entorno_limpio(), patch.dict(os.environ, {
                    "CLAUDE_CODE_SESSION_ID": "dc6db60c",
                    "CODEX_THREAD_ID": "hilo-1",
                    "PATH": "/bin", "HOME": "/Users/x"}):
                self.assertEqual(pasar(b"v1"), [])  # fija la huella
                salida = pasar(b"v2")               # cambia: reinicia
        self.assertIn("reiniciado", salida[0])
        self.assertEqual(visto["cmd"], ["/fake/opencode", "service", "restart"])
        env = visto["env"]
        self.assertNotIn("CLAUDE_CODE_SESSION_ID", env)
        self.assertNotIn("CODEX_THREAD_ID", env)
        self.assertEqual(env["PATH"], "/bin")
        self.assertEqual(env["HOME"], "/Users/x")

    def test_candado_cp_el_dev_no_hereda_las_variables_ajenas(self):
        visto = {}

        def popen(cmd, **kw):
            visto["cmd"], visto["env"] = cmd, dict(kw["env"] or {})
            return types.SimpleNamespace(stdout=io.StringIO(""),
                                         kill=lambda: None,
                                         wait=lambda: 0,
                                         poll=lambda: 0)

        with entorno_limpio(), patch.dict(os.environ, {
                "CLAUDE_CODE_SESSION_ID": "dc6db60c",
                "CODEX_THREAD_ID": "hilo-1",
                "PATH": "/bin", "HOME": "/Users/x"}), \
                patch("launcher.launch.subprocess.Popen", side_effect=popen):
            env = puerto.entorno_sin_sesiones("opencode")
            salida = lanzar._stream_run(
                ["/fake/opencode", "run"], "prompt", "/repo",
                lambda sid: None, lambda linea: None, env=env)
        self.assertEqual(salida[2], 0)
        self.assertEqual(visto["cmd"][:2], ["/fake/opencode", "run"])
        self.assertNotIn("CLAUDE_CODE_SESSION_ID", visto["env"])
        self.assertNotIn("CODEX_THREAD_ID", visto["env"])
        self.assertEqual(visto["env"]["PATH"], "/bin")
        self.assertEqual(visto["env"]["HOME"], "/Users/x")

    def test_candado_cpp_la_primitiva_toma_los_nombres_de_cada_adapter(self):
        dobles = {"dual": types.SimpleNamespace(VARIABLES_SESION=("X_SID",))}
        base = {"X_SID": "x", "CLAUDE_CODE_SESSION_ID": "heredada", "PATH": "/bin"}
        with adapters_dobles(dobles):
            limpio = puerto.entorno_sin_sesiones(env=base, dir_adapters="x")
            propio = puerto.entorno_sin_sesiones("dual", env=base, dir_adapters="x")
        self.assertNotIn("X_SID", limpio)
        self.assertIn("CLAUDE_CODE_SESSION_ID", limpio)
        self.assertEqual(limpio["PATH"], "/bin")
        self.assertEqual(propio["X_SID"], "x")  # `propio` conserva la suya

    def test_candado_cpp_estructural_el_nucleo_no_nombra_variables(self):
        raiz = Path(__file__).resolve().parents[2]
        encontrados = []
        for ruta in (raiz / "scripts").rglob("*.py"):
            if "tests" in ruta.relative_to(raiz).parts:
                continue
            for i, linea in enumerate(
                    ruta.read_text(encoding="utf-8").splitlines(), 1):
                for var in VARS[:3]:
                    if var in linea:
                        encontrados.append(f"{ruta.relative_to(raiz)}:{i} {var}")
        self.assertEqual(encontrados, [])


class FirmaTest(unittest.TestCase):
    def test_candado_d_la_suplantacion_de_598_no_firma_ni_escribe(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = os.path.join(tmp, "inbox")
            os.makedirs(root)
            archivo = Path(root, ".pm-sessions.json")
            archivo.write_text(json.dumps({
                "claude": {"harness": "claude", "id": "dc6db60c",
                           "proceso": {"pid": 111, "inicio": "I-VIVO"}}}),
                encoding="utf-8")
            antes = archivo.read_bytes()
            mods = {
                "claude": doble_adapter("claude", "CLAUDE_CODE_SESSION_ID",
                                        "claude", TABLA_SERVE),
                "opencode": doble_adapter("opencode", "OPENCODE_SESSION_ID",
                                          "opencode-real", TABLA_SERVE),
            }
            with entorno_limpio(), patch.dict(os.environ, {
                    "CLAUDE_CODE_SESSION_ID": "dc6db60c"}), \
                    adapters_dobles(mods), \
                    patch("harness.inicio_proceso", return_value="I-VIVO"):
                with self.assertRaisesRegex(ValueError, "sin sesión reconocible"):
                    puerto.sesion_registrada(root, "claude")
            self.assertEqual(archivo.read_bytes(), antes)


class MatrizTest(unittest.TestCase):
    def test_candado_8_los_cuatro_adapters_declaran_sus_variables(self):
        for nombre in ("claude", "codex", "opencode", "ficticio"):
            with self.subTest(adapter=nombre):
                mod = puerto.cargar(ADAPTERS, nombre)
                variables = getattr(mod, "VARIABLES_SESION", None)
                self.assertIsInstance(variables, tuple)
                self.assertTrue(variables)
                self.assertTrue(all(isinstance(v, str) and v for v in variables))


if __name__ == "__main__":
    unittest.main()
