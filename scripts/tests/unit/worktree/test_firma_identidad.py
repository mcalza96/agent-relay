"""Candados FIRMA-IDENTIDAD + FIRMA-PROCESO: una firma y un `--candados-ok`
registran y verifican la sesión y el proceso que los emite.

- Rojo sin el fix: con `AGENT_RELAY_BUZON=claude` y una sesión distinta de la
  registrada para claude, `aprobar` hoy escribe la fila; con el fix la rechaza
  y no escribe.
- Con la sesión registrada, `aprobar` escribe la fila con `sesion` y `harness`.
- Sin sesión reconocible (el puerto devuelve `None`), `aprobar` rechaza.
- `mergear --candados-ok` desde una sesión no registrada rechaza; desde la
  registrada deja `sesion` en el recibo.
- FIRMA-PROCESO: dos procesos con la misma sesión no firman a la vez. La
  entrada guarda `proceso: {pid, inicio}`: sin concesión o con dueño muerto
  el proceso toma y firma; con dueño vivo ajeno se rechaza sin escribir
  nombrando el pid dueño; con dueño propio se firma. Un pid reutilizado
  (otra hora de arranque) no hereda. Sin proceso reconocible con buzón
  registrado se rechaza.
- Ninguna línea nueva del núcleo nombra un harness ni una variable de entorno
  de un harness.

Unitarios puros (protocolo-tests): dobles del puerto (`harness.sesion_actual`,
`harness.proceso_sesion`, `harness.inicio_proceso`), del árbol de procesos y
del reloj; variables de sesión del entorno limpiadas; ningún proceso real.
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

import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
import harness as puerto  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: aprobar/candados_stamp deciden en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: aprobar/candados_stamp deciden en el binario real

CANDADO_GLOBAL = True
HEAD = "a" * 40
VARS_SESION = ("OPENCODE_SESSION_ID", "CLAUDE_CODE_SESSION_ID", "CODEX_THREAD_ID")
ADAPTERS = str(Path(__file__).resolve().parents[4] / "adapters")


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


@contextlib.contextmanager
def proceso_doblado(pid=4242, inicio="Sat Nov  7 23:42:58 2026"):
    """Doble del puerto de proceso y del reloj: sin procesos reales."""
    with patch("harness.proceso_sesion", return_value=pid), \
         patch("harness.inicio_proceso", return_value=inicio):
        yield


PROHIBIDOS = ("registrar", "--reemplazar", "--sesion")


class PuertoSesionActualTest(unittest.TestCase):
    def test_pregunta_a_cada_adapter_y_toma_la_primera_valida(self):
        sin_fn = SimpleNamespace()
        def explota():
            raise RuntimeError("sin puerto")
        mod_valido = SimpleNamespace(sesion_actual=lambda: ("alguno", "ses-1"))
        with patch("harness.adaptadores", return_value=["a", "b", "c"]), \
                patch("harness.cargar", side_effect=[sin_fn, RuntimeError("roto"), mod_valido]), \
                patch("harness.proceso_sesion", lambda *a, **kw: 4242):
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
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), proceso_doblado():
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


@integracion  # RUST-61: aprobar (request.approve) decide en el binario real
@lento("firma de la PR en el binario relay")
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
        config_local(self.project).write_text(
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
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), proceso_doblado():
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


@integracion  # RUST-61: candados_stamp decide en el binario real
@lento("candados_ok de la PR en el binario relay")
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
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), proceso_doblado(), \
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


class RegistroClaudeTest(unittest.TestCase):
    def test_el_mismo_registrar_sirve_para_el_buzon_claude(self):
        import wakeup.wake as despertar
        with tempfile.TemporaryDirectory() as tmp:
            entrada = despertar.registrar_sesion(tmp, "claude", "claude", "ses-x")
        self.assertEqual(entrada, {"harness": "claude", "id": "ses-x"})


class NucleoSinHarnessTest(unittest.TestCase):
    def test_nucleo_sin_harness_ni_variables_de_harness(self):
        raiz = Path(__file__).resolve().parents[4]
        # El puerto nunca nombra harnesses: es genérico por construcción.
        for i, linea in enumerate(
                (raiz / "scripts/harness.py").read_text(encoding="utf-8").splitlines(), 1):
            self.assertNotRegex(linea, r"(?i)opencode|claude|codex",
                                f"scripts/harness.py:{i}")
        # Ninguna línea del núcleo lee la variable de sesión de un harness
        # (el puerto pregunta a cada adapter por la suya) ni nombra codex.
        for relativo in ("scripts/harness.py", "scripts/worktree/close.py",
                         "scripts/worktree/approvals.py"):
            for i, linea in enumerate(
                    (raiz / relativo).read_text(encoding="utf-8").splitlines(), 1):
                self.assertNotRegex(linea, r"(?i)codex", f"{relativo}:{i}")
                for var in VARS_SESION:
                    self.assertNotIn(var, linea, f"{relativo}:{i}")


class PuertoProcesoSesionTest(unittest.TestCase):
    def test_pregunta_a_cada_adapter_y_toma_el_primer_pid_valido(self):
        sin_fn = SimpleNamespace()
        def explota():
            raise RuntimeError("sin puerto")
        mod_valido = SimpleNamespace(proceso_sesion=lambda: 4242)
        with patch("harness.adaptadores", return_value=["a", "b", "c"]), \
                patch("harness.cargar", side_effect=[sin_fn, RuntimeError("roto"), mod_valido]):
            self.assertEqual(puerto.proceso_sesion(), 4242)

    def test_sin_proceso_reconocible_devuelve_none(self):
        with patch("harness.adaptadores", return_value=["a"]), \
                patch("harness.cargar",
                      return_value=SimpleNamespace(proceso_sesion=lambda: None)):
            self.assertIsNone(puerto.proceso_sesion())

    def test_pids_invalidos_se_ignoran(self):
        for raro in (0, 1, -5, True, "4242", 4.5, (4242,)):
            with patch("harness.adaptadores", return_value=["a"]), \
                    patch("harness.cargar",
                          return_value=SimpleNamespace(proceso_sesion=lambda r=raro: r)):
                self.assertIsNone(puerto.proceso_sesion(), raro)

    def test_primitiva_sube_por_ancestros(self):
        propios = frozenset({"miexe"})
        tabla = {1: (0, "init"), 200: (1, "/usr/local/bin/MiExe --resume x"),
                 300: (200, "python3 firma")}
        self.assertEqual(puerto.proceso_por_ejecutable(propios, tabla=tabla, yo=300), 200)
        sin_dueno = {1: (0, "init"), 300: (1, "python3 firma")}
        self.assertIsNone(puerto.proceso_por_ejecutable(propios, tabla=sin_dueno, yo=300))
        ajeno = {1: (0, "init"), 200: (1, "otro --resume x"), 300: (200, "python3 firma")}
        self.assertIsNone(puerto.proceso_por_ejecutable(propios, tabla=ajeno, yo=300))

    def test_primitiva_acepta_lineas_de_ps(self):
        lineas = ["      1     0 init",
                  "    200     1 /usr/local/bin/miexe --resume x",
                  "    300   200 python3 firma"]
        self.assertEqual(
            puerto.proceso_por_ejecutable(frozenset({"miexe"}), tabla=lineas, yo=300), 200)

    def test_primitiva_con_ps_roto_falla_cerrado(self):
        def explota():
            raise OSError("sin ps")
        self.assertIsNone(
            puerto.proceso_por_ejecutable(frozenset({"miexe"}), correr=explota))

    def test_cada_adapter_reconoce_su_ejecutable(self):
        casos = (("opencode", "opencode --resume ses_x"),
                 ("opencode", "/Users/x/.opencode/bin/opencode-real serve --service"),
                 ("claude", "/usr/local/bin/Claude --resume 59e9d8b2"),
                 ("codex", "codex exec --json"))
        for nombre, comando in casos:
            with self.subTest(adapter=nombre), entorno_limpio():
                mod = puerto.cargar(ADAPTERS, nombre)
                tabla = {1: (0, "init"), 200: (1, comando), 300: (200, "python3 firma")}
                self.assertEqual(mod.proceso_sesion(tabla=tabla, yo=300), 200)

    def test_opencode_reconoce_serve_real_con_hijo_pty(self):
        # Forma real medida (M-417): el PO corre bajo `opencode-real
        # serve`; el hijo pty cuelga de ese pid.
        mod = puerto.cargar(ADAPTERS, "opencode")
        lineas = ["      1     0 init",
                  "  76010     1 /Users/x/.opencode/bin/opencode-real serve --service",
                  "  54416 76010 /Users/x/.cache/opencode/bin/opencode-pty/0.5.2/opencode-pty daemon"]
        self.assertEqual(
            mod.proceso_sesion(tabla=lineas, yo=54416), 76010)

    def test_proceso_sesion_con_harness_solo_pregunta_a_ese_adapter(self):
        visto = []
        def fake_cargar(_, nombre):
            visto.append(nombre)
            if nombre == "claude":
                return SimpleNamespace(proceso_sesion=lambda: 111)
            return SimpleNamespace(proceso_sesion=lambda: 222)
        with patch("harness.adaptadores", return_value=["opencode", "claude"]), \
                patch("harness.cargar", side_effect=fake_cargar):
            self.assertEqual(puerto.proceso_sesion(harness="claude"), 111)
        self.assertEqual(visto, ["claude"])


class InicioProcesoTest(unittest.TestCase):
    def test_devuelve_la_hora_recortada(self):
        vistos = {}
        def correr(cmd, env):
            vistos["cmd"] = cmd
            vistos["env"] = env
            return SimpleNamespace(returncode=0, stdout="  Sat Nov  7 23:42:58 2026\n")
        self.assertEqual(puerto.inicio_proceso(4242, correr=correr),
                         "Sat Nov  7 23:42:58 2026")
        self.assertEqual(vistos["cmd"], ["ps", "-p", "4242", "-o", "lstart="])
        self.assertEqual(vistos["env"]["LC_ALL"], "C")

    def test_sin_salida_o_pid_ausente_devuelve_none(self):
        self.assertIsNone(puerto.inicio_proceso(
            4242, correr=lambda c, e: SimpleNamespace(returncode=0, stdout="  \n")))
        self.assertIsNone(puerto.inicio_proceso(
            4242, correr=lambda c, e: SimpleNamespace(returncode=1, stdout="")))

    def test_error_del_ps_devuelve_none(self):
        self.assertIsNone(puerto.inicio_proceso(
            4242, correr=lambda c, e: SimpleNamespace(returncode=2, stdout="x")))
        def explota(cmd, env):
            raise OSError("sin ps")
        self.assertIsNone(puerto.inicio_proceso(4242, correr=explota))

    def test_pid_invalido_no_corre_nada(self):
        def explota(cmd, env):
            raise AssertionError("no debe observar nada")
        for raro in (0, 1, -3, True, "4242", None):
            self.assertIsNone(puerto.inicio_proceso(raro, correr=explota), raro)


class ConcesionProcesoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = str(Path(self.tmp.name) / "inbox")
        os.makedirs(self.root)

    def registrar(self, buzon, harness, sid, proceso=None):
        entrada = {"harness": harness, "id": sid}
        if proceso is not None:
            entrada["proceso"] = proceso
        Path(self.root, ".pm-sessions.json").write_text(
            json.dumps({buzon: entrada}), encoding="utf-8")

    def crudo(self):
        return Path(self.root, ".pm-sessions.json").read_bytes()

    def entrada(self, buzon):
        return json.loads(Path(self.root, ".pm-sessions.json").read_text(
            encoding="utf-8"))[buzon]

    def doblar_reloj(self, mapa):
        return patch("harness.inicio_proceso", side_effect=lambda pid: mapa.get(pid))

    def test_sin_concesion_toma_y_firma(self):
        self.registrar("claude", "alguno", "ses-1")
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch("harness.proceso_sesion", return_value=4242), \
                self.doblar_reloj({4242: "I-1"}):
            self.assertEqual(puerto.sesion_registrada(self.root, "claude"),
                             ("alguno", "ses-1"))
        self.assertEqual(self.entrada("claude")["proceso"],
                         {"pid": 4242, "inicio": "I-1"})

    def test_dueno_propio_firma_sin_reescribir(self):
        self.registrar("claude", "alguno", "ses-1", {"pid": 4242, "inicio": "I-1"})
        antes = self.crudo()
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch("harness.proceso_sesion", return_value=4242), \
                self.doblar_reloj({4242: "I-1"}):
            self.assertEqual(puerto.sesion_registrada(self.root, "claude"),
                             ("alguno", "ses-1"))
        self.assertEqual(self.crudo(), antes)

    def test_dueno_vivo_ajeno_rechaza_sin_escribir(self):
        self.registrar("claude", "alguno", "ses-1", {"pid": 111, "inicio": "I-VIEJO"})
        antes = self.crudo()
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch("harness.proceso_sesion", return_value=222), \
                self.doblar_reloj({222: "I-NUEVO", 111: "I-VIEJO"}):
            with self.assertRaises(ValueError) as ctx:
                puerto.sesion_registrada(self.root, "claude")
        texto = str(ctx.exception)
        self.assertIn("111", texto)  # nombra el pid dueño
        self.assertIn("solo el dueño", texto)
        for prohibido in PROHIBIDOS:
            self.assertNotIn(prohibido, texto)
        self.assertEqual(self.crudo(), antes)

    def test_dueno_muerto_toma_concesion(self):
        self.registrar("claude", "alguno", "ses-1", {"pid": 111, "inicio": "I-VIEJO"})
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch("harness.proceso_sesion", return_value=222), \
                self.doblar_reloj({222: "I-NUEVO", 111: None}):
            self.assertEqual(puerto.sesion_registrada(self.root, "claude"),
                             ("alguno", "ses-1"))
        self.assertEqual(self.entrada("claude")["proceso"],
                         {"pid": 222, "inicio": "I-NUEVO"})

    def test_pid_reciclado_no_hereda_concesion(self):
        self.registrar("claude", "alguno", "ses-1", {"pid": 111, "inicio": "I-VIEJO"})
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch("harness.proceso_sesion", return_value=111), \
                self.doblar_reloj({111: "I-NUEVO"}):
            self.assertEqual(puerto.sesion_registrada(self.root, "claude"),
                             ("alguno", "ses-1"))
        self.assertEqual(self.entrada("claude")["proceso"],
                         {"pid": 111, "inicio": "I-NUEVO"})

    def test_sin_proceso_reconocible_rechaza(self):
        self.registrar("claude", "alguno", "ses-1")
        antes = self.crudo()
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch("harness.proceso_sesion", return_value=None):
            with self.assertRaisesRegex(ValueError, "sin proceso reconocible"):
                puerto.sesion_registrada(self.root, "claude")
        self.assertEqual(self.crudo(), antes)

    def test_inicio_no_observable_rechaza_sin_escribir(self):
        self.registrar("claude", "alguno", "ses-1")
        antes = self.crudo()
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch("harness.proceso_sesion", return_value=4242), \
                self.doblar_reloj({4242: None}):
            with self.assertRaises(ValueError) as ctx:
                puerto.sesion_registrada(self.root, "claude")
        self.assertIn("solo el dueño", str(ctx.exception))
        self.assertEqual(self.crudo(), antes)

    def test_rechazos_no_sugieren_comandos(self):
        self.registrar("claude", "alguno", "ses-1", {"pid": 111, "inicio": "I-VIEJO"})
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch("harness.proceso_sesion", return_value=222), \
                self.doblar_reloj({222: "I-NUEVO", 111: "I-VIEJO"}):
            with self.assertRaises(ValueError) as ctx:
                puerto.sesion_registrada(self.root, "claude")
        dueno = str(ctx.exception)
        with entorno_limpio(), doblar_sesion(("alguno", "ses-1")), \
                patch("harness.proceso_sesion", return_value=None):
            with self.assertRaises(ValueError) as ctx:
                puerto.sesion_registrada(self.root, "claude")
        sin_proceso = str(ctx.exception)
        for texto in (dueno, sin_proceso):
            self.assertIn("solo el dueño", texto)
            for prohibido in PROHIBIDOS:
                self.assertNotIn(prohibido, texto)

    def test_entrada_legada_toma_concesion(self):
        Path(self.root, ".pm-sessions.json").write_text(
            json.dumps({"claude": "ses-1"}), encoding="utf-8")
        with entorno_limpio(), doblar_sesion(("opencode", "ses-1")), \
                patch("harness.proceso_sesion", return_value=4242), \
                self.doblar_reloj({4242: "I-1"}):
            self.assertEqual(puerto.sesion_registrada(self.root, "claude"),
                             ("opencode", "ses-1"))
        entrada = self.entrada("claude")
        self.assertEqual(entrada["proceso"], {"pid": 4242, "inicio": "I-1"})
        self.assertEqual((entrada["harness"], entrada["id"]), ("opencode", "ses-1"))

    def test_concesion_pregunta_solo_al_adapter_verificado(self):
        # Sesión anidada (opencode bajo claude): el pid ajeno de otro
        # adapter no se toma como propio.
        self.registrar("claude", "claude", "ses-1")
        vistos = {}
        def fake_proceso_sesion(harness=None, **kw):
            vistos["harness"] = harness
            return 4242
        with entorno_limpio(), doblar_sesion(("claude", "ses-1")), \
                patch("harness.proceso_sesion", side_effect=fake_proceso_sesion), \
                self.doblar_reloj({4242: "I-1"}):
            self.assertEqual(puerto.sesion_registrada(self.root, "claude"),
                             ("claude", "ses-1"))
        self.assertEqual(vistos.get("harness"), "claude")


if __name__ == "__main__":
    unittest.main()
