"""Candados FIRMA-IDENTIDAD: una firma y un `--candados-ok` registran y verifican la sesión que los emite.

- Rojo sin el fix: con `AGENT_RELAY_BUZON=claude` y una sesión distinta de la
  registrada para claude, `aprobar` hoy escribe la fila; con el fix la rechaza
  y no escribe.
- Con la sesión registrada, `aprobar` escribe la fila con `sesion` y `harness`.
- Sin sesión reconocible (el puerto devuelve `None`), `aprobar` rechaza.
- `mergear --candados-ok` desde una sesión no registrada rechaza; desde la
  registrada deja `sesion` en el recibo.
- Ninguna línea nueva del núcleo nombra un harness ni una variable de entorno
  de un harness.

Unitarios puros (protocolo-tests): dobles del puerto (`harness.sesion_actual`)
y variables de sesión del entorno limpiadas; ningún proceso real.
"""
import contextlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from dw import aprobaciones  # noqa: E402
from dw import cierre as dw_cierre  # noqa: E402
import harness as puerto  # noqa: E402

CANDADO_GLOBAL = True
HEAD = "a" * 40
VARS_SESION = ("OPENCODE_SESSION_ID", "CLAUDE_CODE_SESSION_ID", "CODEX_THREAD_ID")
ADAPTERS = str(Path(__file__).resolve().parents[2] / "adapters")


@contextlib.contextmanager
def entorno_limpio():
    """Sin variables de sesión: lo que el puerto ve sale solo del doble."""
    previos = {k: os.environ.get(k) for k in VARS_SESION}
    for k in VARS_SESION:
        os.environ.pop(k, None)
    try:
        yield
    finally:
        for k, v in previos.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v


def doblar_sesion(actual):
    """Doble del puerto: `harness.sesion_actual` devuelve `actual`."""
    return patch("harness.sesion_actual", return_value=actual)


class PuertoSesionActualTest(unittest.TestCase):
    def test_pregunta_a_cada_adapter_y_toma_la_primera_valida(self):
        sin_fn = SimpleNamespace()
        def explota():
            raise RuntimeError("sin puerto")
        mod_valido = SimpleNamespace(sesion_actual=lambda: ("alguno", "ses-1"))
        with patch("harness.adaptadores", return_value=["a", "b", "c"]), \
                patch("harness.cargar", side_effect=[sin_fn, RuntimeError("roto"), mod_valido]):
            self.assertEqual(puerto.sesion_actual(), ("alguno", "ses-1"))

    def test_sin_sesion_reconocible_devuelve_none(self):
        with patch("harness.adaptadores", return_value=["a"]), \
                patch("harness.cargar", return_value=SimpleNamespace(sesion_actual=lambda: None)):
            self.assertIsNone(puerto.sesion_actual())

    def test_respuestas_con_otra_forma_se_ignoran(self):
        for rara in ("texto", ("sola",), ("", "ses-1"), ("h", ""), ("h", None)):
            with patch("harness.adaptadores", return_value=["a"]), \
                    patch("harness.cargar",
                          return_value=SimpleNamespace(sesion_actual=lambda r=rara: r)):
                self.assertIsNone(puerto.sesion_actual(), rara)

    def test_cada_adapter_real_lee_lo_que_su_harness_expone(self):
        casos = (("opencode", "OPENCODE_SESSION_ID"),
                 ("claude", "CLAUDE_CODE_SESSION_ID"),
                 ("codex", "CODEX_THREAD_ID"))
        for nombre, var in casos:
            with self.subTest(adapter=nombre), entorno_limpio():
                mod = puerto.cargar(ADAPTERS, nombre)
                self.assertIsNone(mod.sesion_actual())
                with patch.dict(os.environ, {var: "ses-x"}):
                    actual = mod.sesion_actual()
                self.assertEqual(actual, (nombre, "ses-x"))


class SesionRegistradaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = str(Path(self.tmp.name) / "inbox")
        os.makedirs(self.root)

    def registrar(self, buzon, harness, sid):
        path = Path(self.root) / ".pm-sessions.json"
        path.write_text(json.dumps({buzon: {"harness": harness, "id": sid}}),
                        encoding="utf-8")

    def test_coincide_devuelve_el_par(self):
        self.registrar("claude", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")):
            self.assertEqual(puerto.sesion_registrada(self.root, "claude"),
                             ("alguno", "ses-1"))

    def test_distinta_rechaza_y_no_sugiere_como_registrarla(self):
        self.registrar("claude", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-otra")):
            with self.assertRaisesRegex(ValueError, "solo el dueño"):
                puerto.sesion_registrada(self.root, "claude")

    def test_sin_sesion_con_registro_rechaza(self):
        self.registrar("claude", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(None):
            with self.assertRaisesRegex(ValueError, "sin sesión reconocible"):
                puerto.sesion_registrada(self.root, "claude")

    def test_rechazos_nombran_registrada_y_no_sugieren_comandos(self):
        self.registrar("claude", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-otra")):
            with self.assertRaises(ValueError) as ctx:
                puerto.sesion_registrada(self.root, "claude")
        distinta = str(ctx.exception)
        self.assertIn("ses-otra", distinta)  # la del proceso
        self.assertIn("ses-1", distinta)  # la registrada, con su id
        self.assertIn("alguno", distinta)
        with entorno_limpio(), doblar_sesion(None):
            with self.assertRaises(ValueError) as ctx:
                puerto.sesion_registrada(self.root, "claude")
        sin_sesion = str(ctx.exception)
        self.assertIn("ses-1", sin_sesion)
        self.assertIn("alguno", sin_sesion)
        for texto in (distinta, sin_sesion):
            self.assertIn("solo el dueño", texto)
            for prohibido in ("registrar", "--reemplazar", "--sesion"):
                self.assertNotIn(prohibido, texto)

    def test_registro_legado_sin_harness_igual_rechaza_nombrando_id(self):
        path = Path(self.root) / ".pm-sessions.json"
        path.write_text(json.dumps({"claude": "ses-1"}), encoding="utf-8")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-otra")):
            with self.assertRaises(ValueError) as ctx:
                puerto.sesion_registrada(self.root, "claude")
        texto = str(ctx.exception)
        self.assertIn("ses-1", texto)
        self.assertIn("solo el dueño", texto)
        for prohibido in ("registrar", "--reemplazar", "--sesion"):
            self.assertNotIn(prohibido, texto)

    def test_sin_registro_para_el_buzon_no_hay_nada_que_verificar(self):
        with entorno_limpio(), doblar_sesion(("alguno", "ses-otra")):
            self.assertIsNone(puerto.sesion_registrada(self.root, "claude"))
        with entorno_limpio(), doblar_sesion(None):
            self.assertIsNone(puerto.sesion_registrada(self.root, "claude"))


class AprobarFirmaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.root = base / "inbox"
        self.root.mkdir()
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n',
            encoding="utf-8")

    def registrar(self, buzon, harness, sid):
        (self.root / ".pm-sessions.json").write_text(
            json.dumps({buzon: {"harness": harness, "id": sid}}), encoding="utf-8")

    def aprobar(self, buzon):
        with patch("inbox.launch_records",
                   return_value=[{"project": str(self.project)}]), \
                patch("gestion.raiz_gestion", return_value=str(self.gestion)), \
                patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            return aprobaciones.aprobar(str(self.root), 7, HEAD)

    def filas(self):
        path = self.gestion / ".sesiones/aprobaciones.jsonl"
        if not path.is_file():
            return []
        return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]

    def test_rojo_sesion_distinta_rechaza_y_no_escribe(self):
        self.registrar("claude", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-otra")):
            with self.assertRaisesRegex(ValueError, "solo el dueño"):
                self.aprobar("claude")
        self.assertEqual(self.filas(), [])

    def test_sesion_registrada_escribe_sesion_y_harness(self):
        self.registrar("claude", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")):
            fila = self.aprobar("claude")
        self.assertEqual((fila["por"], fila["sesion"], fila["harness"]),
                         ("tecnica", "ses-1", "alguno"))
        self.assertEqual(self.filas(), [fila])

    def test_sin_sesion_con_registro_rechaza(self):
        self.registrar("PO", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(None):
            with self.assertRaisesRegex(ValueError, "sin sesión reconocible"):
                self.aprobar("PO")
        self.assertEqual(self.filas(), [])

    def test_sin_registro_para_el_buzon_escribe_sin_sesion(self):
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")):
            fila = self.aprobar("PO")
        self.assertEqual(fila["por"], "po")
        self.assertNotIn("sesion", fila)
        self.assertNotIn("harness", fila)


class CandadosOkFirmaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = str(Path(self.tmp.name) / "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        self.recibo = {"id": "T-1--PM-x--001", "status": "delivered"}
        self.ruta = Path(self.root) / ".lanzar" / "T-1--PM-x--001.delivery"
        self.ruta.write_text(json.dumps(self.recibo), encoding="utf-8")

    def registrar(self, buzon, harness, sid):
        Path(self.root, ".pm-sessions.json").write_text(
            json.dumps({buzon: {"harness": harness, "id": sid}}), encoding="utf-8")

    def leer_recibo(self):
        return json.loads(self.ruta.read_text(encoding="utf-8"))

    def test_verde_guarda_motivo_y_firma(self):
        self.registrar("PO", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PO"}):
            firma = aprobaciones._registrar_candados_ok(self.root, "T-1--PM-x--001",
                                                     "limpieza: el test no probaba nada")
        self.assertEqual(firma, ("PO", "alguno", "ses-1"))
        datos = self.leer_recibo()
        self.assertEqual(datos["candados_ok"], "limpieza: el test no probaba nada")
        self.assertEqual(datos["candados_ok_firma"],
                         {"buzon": "PO", "harness": "alguno", "sesion": "ses-1"})

    def test_rojo_no_escribe_el_recibo(self):
        self.registrar("PO", "alguno", "ses-1")
        antes = self.ruta.read_bytes()
        with entorno_limpio(), doblar_sesion(("alguno", "ses-otra")), \
                patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PO"}):
            with self.assertRaisesRegex(ValueError, "solo el dueño"):
                aprobaciones._registrar_candados_ok(self.root, "T-1--PM-x--001", "motivo")
        self.assertEqual(self.ruta.read_bytes(), antes)

    def test_sin_motivo_no_hace_nada(self):
        self.registrar("PO", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-otra")), \
                patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PO"}):
            self.assertIsNone(aprobaciones._registrar_candados_ok(
                self.root, "T-1--PM-x--001", "   "))
        self.assertEqual(self.leer_recibo(), self.recibo)

    def test_retoque_con_flags_y_sesion_ajena_rechaza_antes_de_la_red(self):
        self.registrar("PO", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-otra")), \
                patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PO"}):
            with self.assertRaisesRegex(ValueError, "solo el dueño"):
                dw_cierre.retoque(self.root, 7, "motivo")


class RegistroClaudeTest(unittest.TestCase):
    def test_el_mismo_registrar_sirve_para_el_buzon_claude(self):
        import despertar
        with tempfile.TemporaryDirectory() as tmp:
            entrada = despertar.registrar_sesion(tmp, "claude", "claude", "ses-x")
        self.assertEqual(entrada, {"harness": "claude", "id": "ses-x"})


class NucleoSinHarnessTest(unittest.TestCase):
    def test_nucleo_sin_harness_ni_variables_de_harness(self):
        raiz = Path(__file__).resolve().parents[2]
        # El puerto nunca nombra harnesses: es genérico por construcción.
        for i, linea in enumerate(
                (raiz / "scripts/harness.py").read_text(encoding="utf-8").splitlines(), 1):
            self.assertNotRegex(linea, r"(?i)opencode|claude|codex",
                                f"scripts/harness.py:{i}")
        # Ninguna línea del núcleo lee la variable de sesión de un harness
        # (el puerto pregunta a cada adapter por la suya) ni nombra codex.
        for relativo in ("scripts/harness.py", "scripts/dw/cierre.py",
                         "scripts/dw/aprobaciones.py"):
            for i, linea in enumerate(
                    (raiz / relativo).read_text(encoding="utf-8").splitlines(), 1):
                self.assertNotRegex(linea, r"(?i)codex", f"{relativo}:{i}")
                for var in VARS_SESION:
                    self.assertNotIn(var, linea, f"{relativo}:{i}")


if __name__ == "__main__":
    unittest.main()
