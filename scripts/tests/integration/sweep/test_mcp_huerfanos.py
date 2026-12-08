"""MCP-HUERFANOS: al terminar un dev no quedan procesos con cwd en su worktree.

La regla común (`wake_nucleo.terminar_procesos_worktree`, por cwd y sin
nombrar ningún harness) la llaman la detección (`vigilar.avisar_terminados`,
una vez por dev) y el retiro (`dw/nucleo._retirar_worktree`, que cubre
`cerrar` y `descartar`). `liberar(sid, directorio)` libera el estado del
harness; la base no hace nada.
"""
import importlib.util
import inspect
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")
ADAPTERS = os.path.join(HERE, "../../adapters")
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
import harness as puerto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from doble_ficticio import con_controles
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _cargar_falso():
    spec = importlib.util.spec_from_file_location(
        "puerto_ficticio_huerfanos", os.path.join(ADAPTERS, "ficticio", "harness.py"))
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def _terminar_hijo(p) -> None:
    """Cosecha un hijo spawnado por el test (best-effort, fuera de los métodos)."""
    try:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=5)
    except Exception:
        pass


class ReglaCwdTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.wt = os.path.join(self.tmp.name, "wt-dev")
        self.fuera = os.path.join(self.tmp.name, "principal")
        os.makedirs(self.wt)
        os.makedirs(self.fuera)
        self.hijos = []

    def tearDown(self):
        for p in self.hijos:
            _terminar_hijo(p)
        self.tmp.cleanup()

    def _sleep_en(self, cwd):
        import subprocess
        p = subprocess.Popen(["/bin/sleep", "60"], cwd=cwd)
        self.hijos.append(p)
        return p

    @integracion
    @lento('sleep real dentro del worktree: la regla lo mata por cwd')
    def test_mata_cwd_dentro(self):
        p = self._sleep_en(self.wt)
        res = wake_nucleo.terminar_procesos_worktree(self.wt, gracia_s=0.5)
        self.assertIn(p.pid, res["terminados"], res)
        self.assertEqual(res["siguen"], [])
        self.assertIsNotNone(p.poll())

    @integracion
    @lento('sleep real fuera del worktree: la regla no debe tocarlo')
    def test_no_toca_fuera(self):
        p = self._sleep_en(self.fuera)
        res = wake_nucleo.terminar_procesos_worktree(self.wt, gracia_s=0.5)
        self.assertEqual(res["terminados"], [])
        self.assertEqual(res["siguen"], [])
        self.assertIsNone(p.poll(), "un proceso fuera del worktree sigue vivo")

    def test_excluye_propio(self):
        res = wake_nucleo.terminar_procesos_worktree(
            self.wt, tabla={os.getpid(): self.wt})
        self.assertEqual(res["terminados"], [])
        self.assertEqual(res["siguen"], [])

    @integracion
    @lento('sleep real con directorio inválido: la regla no debe matar nada')
    def test_directorio_invalido_no_toca_nada(self):
        p = self._sleep_en(self.wt)
        res = wake_nucleo.terminar_procesos_worktree("", tabla={p.pid: self.wt})
        self.assertEqual(res["terminados"], [])
        self.assertTrue(res["fallos"])
        self.assertIsNone(p.poll())

    def test_fallo_al_matar_se_anota(self):
        def _mata(pid, sig):
            raise PermissionError("denegado")
        res = wake_nucleo.terminar_procesos_worktree(
            self.wt, tabla={424242: self.wt}, matar=_mata)
        self.assertEqual(res["terminados"], [])
        self.assertTrue(res["fallos"], res)


class DeteccionLimpiaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.project = os.path.join(self.tmp.name, "proj")
        self.wt = os.path.join(self.tmp.name, "wt-dev")
        os.makedirs(self.wt)
        self.root = os.path.join(self.project, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.project, ".git"), exist_ok=True)
        with open(str(config_local(self.project)), "w") as f:
            f.write('gestion = "."\n')
        for box in ("PO", "PM-x"):
            with open(os.path.join(self.root, box + ".md"), "w") as f:
                f.write("# " + box + "\n")
        self.falso = _cargar_falso()
        self.h = con_controles(self.falso).crear(self.root)
        self.llamadas = []

        def _espia(directorio, **kw):
            self.llamadas.append(directorio)
            return {"terminados": [], "siguen": [], "fallos": []}

        self._real = wake_nucleo.terminar_procesos_worktree
        wake_nucleo.terminar_procesos_worktree = _espia

    def tearDown(self):
        wake_nucleo.terminar_procesos_worktree = self._real
        self.tmp.cleanup()

    def _dev_muerto(self, directorio=None):
        directorio = directorio or self.wt
        sid = self.h.lanzar({"buzon": "PM-x", "rol": "dev", "ticket": "T-1",
                             "padre": None, "directorio": directorio,
                             "prompt": "haz T-1"})
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"session": sid, "pm": "PM-x", "ticket": "T-1",
                                "directory": directorio}) + "\n")
        self.h.enviar(sid, "aviso 1")
        self.h.terminar(sid)
        return sid

    def _log(self):
        try:
            with open(wake_nucleo.log_path(self.root), encoding="utf-8") as f:
                return f.read()
        except OSError:
            return ""

    def test_aviso_limpia_y_libera_una_vez(self):
        sid = self._dev_muerto()
        lines = vigilar.avisar_terminados(self.h, self.root)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn("aviso lanzador", lines[0])
        self.assertEqual(self.llamadas, [self.wt], "la regla corre una vez por dev")
        self.assertEqual(self.h._liberados, [(sid, self.wt)])
        self.assertIn(f"liberado {sid}", self._log())
        self.assertEqual(vigilar.avisar_terminados(self.h, self.root), [])
        self.assertEqual(self.llamadas, [self.wt], "sin segundo aviso no hay segunda limpieza")
        self.assertEqual(self.h._liberados, [(sid, self.wt)])

    def test_fallo_no_impide_aviso(self):
        sid = self._dev_muerto()

        def _rompe(sid_, directorio):
            raise RuntimeError("delete caído")

        self.h.liberar = _rompe
        wake_nucleo.terminar_procesos_worktree = lambda d, **kw: {
            "terminados": [], "siguen": [424242], "fallos": ["424242: sigue vivo tras KILL"]}
        lines = vigilar.avisar_terminados(self.h, self.root)
        self.assertEqual(len(lines), 1, lines)
        self.assertIn(sid, inbox.devs_procesados(self.root))
        texto = self._log()
        self.assertIn(f"liberación falló {sid}", texto)
        self.assertIn("sigue vivo", texto)


class RetiroLimpiaTest(unittest.TestCase):
    def _sleep_en(self, cwd):
        """Proceso real del fixture, nunca en el cuerpo del test (T1)."""
        import subprocess
        p = subprocess.Popen(["/bin/sleep", "60"], cwd=cwd)
        self.addCleanup(_terminar_hijo, p)
        return p

    @integracion
    @lento('sleep real en el worktree: el retiro lo mata antes de fallar')
    def test_retirar_mata_antes_de_fallar(self):
        import contextlib
        import io
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        wt = os.path.join(tmp.name, "wt-dev")
        os.makedirs(wt)
        p = self._sleep_en(wt)
        with contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(ValueError):
                dw_nucleo._retirar_worktree(tmp.name, wt)
        self.assertIsNotNone(p.poll(), "el retiro mata el proceso con cwd dentro")

    def test_cerrar_y_descartar_pasan_por_el_retiro(self):
        descartar = os.path.join(HERE, "..", "..", "crates/relay-cli/src/cmd/dev_worktree_descartar.rs")
        with open(descartar, encoding="utf-8") as f:  # RUST-66: the discard is native
            self.assertIn("retirar_worktree(git, project, dir, true)", f.read())
        cerrar = os.path.join(HERE, "..", "..", "crates/relay-cli/src/cmd/dev_worktree_cerrar.rs")
        with open(cerrar, encoding="utf-8") as f:  # RUST-66-CERRAR: the close is native
            self.assertIn("retirar_worktree(&git, &project, &directory", f.read())


class CandadosNucleoTest(unittest.TestCase):
    def test_nucleo_no_nombra_complementos(self):
        for path in (script("wake_nucleo"),
                     os.path.join(SCRIPTS, "sweep/watch.py"),
                     os.path.join(SCRIPTS, "worktree/state.py"),
                     os.path.join(SCRIPTS, "harness.py")):
            with open(path, encoding="utf-8") as f:
                texto = f.read().lower()
            for palabra in ("codegraph", "mcview"):
                self.assertNotIn(palabra, texto, f"{path} nombra {palabra}")
        for fn in (wake_nucleo.terminar_procesos_worktree,
                   wake_nucleo.procesos_en_worktree,
                   vigilar._limpiar_dev,
                   dw_nucleo._limpiar_worktree,
                   puerto.Harness.liberar):
            fuente = inspect.getsource(fn).lower()
            for palabra in ("codegraph", "mcview", "opencode", "claude", "codex"):
                self.assertNotIn(palabra, fuente,
                                 f"{fn.__name__} nombra {palabra}")

    def test_liberar_declarada_en_cada_adapter(self):
        for nombre in ("ficticio", "opencode", "claude", "codex"):
            mod = puerto.cargar(ADAPTERS, nombre)
            estado = mod.MATRIZ[puerto.LIBERAR]["estado"]
            self.assertIn(estado, ("verificado", "no-soporta"),
                          f"{nombre}.liberar queda {estado}, nunca pendiente")

    def test_base_sin_efecto(self):
        self.assertIsNone(puerto.Harness("/tmp").liberar("sid", "/tmp/wt"))


class OpencodeLiberarTest(unittest.TestCase):
    def test_archiva_y_borra_con_dobles(self):
        import sqlite3
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        project = os.path.join(tmp.name, "proj")
        root = os.path.join(project, "inbox")
        os.makedirs(os.path.join(root, ".lanzar"))
        db_path = os.path.join(tmp.name, "opencode.db")
        db = sqlite3.connect(db_path)
        db.executescript(
            "create table session_v2 (id text, parent_id text, title text, directory text,"
            " time_archived int, time_busy int, time_idle int, time_created int);"
            "create table session_message (session_id text, type text, time_created int,"
            " time_updated int, data text);")
        ahora = 1795217600000
        db.execute("insert into session_v2 values (?,?,?,?,?,?,?,?)",
                   ("ses_dev", None, "dev T-5", project, None, ahora, ahora - 1, ahora))
        db.commit()
        db.close()
        spec = importlib.util.spec_from_file_location(
            "puerto_opencode_huerfanos", os.path.join(ADAPTERS, "opencode", "harness.py"))
        mod = importlib.util.module_from_spec(spec)
        sys.modules["puerto_opencode_huerfanos"] = mod
        spec.loader.exec_module(mod)
        borradas = []
        h = mod.crear(root, db_path=db_path, ejecutar=lambda *a: {"ok": True},
                      borrar_fn=borradas.append)
        resumen = h.liberar("ses_dev", project)
        self.assertIn("ses_dev", resumen)
        self.assertEqual(borradas, ["ses_dev"])
        destino = os.path.join(project, ".sesiones")
        self.assertTrue(os.path.isdir(destino), "el transcript queda archivado")
        self.assertIn("session delete", resumen)


if __name__ == "__main__":
    unittest.main()
