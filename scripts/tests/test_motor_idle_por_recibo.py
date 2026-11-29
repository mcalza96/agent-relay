"""MOTOR-IDLE-POR-RECIBO: con recibo entregado, la sesión del dev ya no bloquea.

La regla vive en una sola primitiva (`nucleo._idle`) y la heredan sus 7 puntos de llamada:
integrar, entregar, cerrar, reubicar, limpiar y descartar. Sin `id` en el entry no hay
recibo que mirar y sigue rigiendo la regla anterior (devolución R3, E1).

Candados:
1. Recibo `delivered`, HEAD limpio en el `commit` del recibo y sesión `ocupada`:
   `_idle` detiene una sola vez y vuelve.
2. Sesión desconocida (`KeyError`) o no observable (`RuntimeError`): no bloquea.
3. HEAD movido después de entregar: sigue bloqueando y no detiene (borde).
4. Sin recibo y sesión ocupada: sigue bloqueando (borde).
5. `cierre.close` hereda la regla: con recibo `verified` y sesión ocupada ya no
   rechaza por sesión.
6. `integrate` no tiene rama propia: una sola referencia a la sesión, `_idle`.

Doble del puerto (`harness.cargar`); el git, los worktrees y los recibos son reales
(git local, sin red ni gate).
"""
import inspect
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parent
sys.path.insert(0, str(AQUI.parent))
sys.path.insert(0, str(AQUI))

from dw import cierre as dw_cierre  # noqa: E402
from dw import lineas as dw_lineas  # noqa: E402
from dw import nucleo as dw_nucleo  # noqa: E402
import repo_base  # noqa: E402
import harness  # noqa: E402
import inbox  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _git(repo, *args):
    return repo_base.ejecutar(repo, *args)


class _Puerto:
    """Doble del puerto: `estado` e `interrumpir` sobre un dict de estados."""

    def __init__(self, estados, interrupciones, desconocida=False, no_observable=False):
        self.estados = estados
        self.interrupciones = interrupciones
        self.desconocida = desconocida
        self.no_observable = no_observable

    def estado(self, sid):
        if self.desconocida:
            raise KeyError(sid)
        if self.no_observable:
            raise RuntimeError("sin observación del runtime")
        return {"estado": self.estados[sid]}

    def interrumpir(self, sid):
        self.interrupciones.append(sid)
        if self.estados.get(sid) == "ocupada":
            self.estados[sid] = "inactiva"
            return True
        return False


class _Cargador:
    def __init__(self, puerto):
        self.puerto = puerto

    def crear(self, root):
        return self.puerto


@integracion
@lento('git real: worktree de entrega, commit y recibo sobre git local')
class MotorIdlePorReciboTest(unittest.TestCase):
    ID = "T-IDLE--PM-test--001"

    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="motor-idle-plantilla-")
        project = Path(cls.tmp_plantilla.name) / "app"
        project.mkdir()
        _git(project, "init", "-q", "-b", "main")
        _git(project, "config", "user.email", "t@example.test")
        _git(project, "config", "user.name", "T")
        (project / "base.txt").write_text("base\n")
        _git(project, "add", ".")
        _git(project, "commit", "-qm", "base")
        cls.tpl_project = project
        cls.tpl_main = _git(project, "rev-parse", "HEAD")

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name).resolve()
        self.root = str(self.base / "inbox")
        (self.base / "inbox" / ".lanzar").mkdir(parents=True)

        self.project = self.base / "app"
        repo_base.clonar(self.project, origen=self.tpl_project)
        self.main = self.tpl_main

        self.workdir = str(self.base / "wt")
        _git(self.project, "worktree", "add", "-b", f"dev/{self.ID}", self.workdir, self.main)
        (Path(self.workdir) / "entrega.txt").write_text("entrega\n")
        _git(self.workdir, "add", "entrega.txt")
        _git(self.workdir, "commit", "-qm", "entrega")
        self.sha = _git(self.workdir, "rev-parse", "HEAD")

        self.entry = {"id": self.ID, "project": str(self.project), "ticket": "T-IDLE",
                      "pm": "PM-test", "session": "ses_x", "harness": "falso",
                      "gestion": str(self.base), "directory": self.workdir,
                      "branch": f"dev/{self.ID}", "base": self.main}
        meta = {k: self.entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory")}
        gitdir = _git(self.workdir, "rev-parse", "--absolute-git-dir")
        Path(gitdir, dw_nucleo.MARKER).write_text(json.dumps(meta) + "\n")

        self.estados = {"ses_x": "ocupada"}
        self.interrupciones = []
        self.puerto = _Puerto(self.estados, self.interrupciones)
        self._harness = mock.patch.object(harness, "cargar",
                                          return_value=_Cargador(self.puerto))
        self._harness.start()
        self.addCleanup(self._harness.stop)
        self.addCleanup(self.tmp.cleanup)

    def recibo(self, status="delivered", commit=None, **extra):
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(commit=commit or self.sha, status=status, **extra)
        inbox.write_request(str(dw_nucleo.receipt(self.root, self.ID)), datos)

    def test_ocupada_con_recibo_sobre_el_commit_se_detiene_y_pasa(self):
        self.recibo()
        try:
            dw_nucleo._idle(self.root, self.entry, "db")
        except ValueError as exc:
            self.fail(f"sin detener al dev con recibo entregado: {exc}")
        self.assertEqual(self.interrupciones, ["ses_x"])
        self.assertEqual(self.estados["ses_x"], "inactiva")

    def test_desconocida_con_recibo_no_bloquea(self):
        self.recibo()
        self.assertNotIn("ses_x", inbox.devs_procesados(self.root))
        self.puerto.desconocida = True
        try:
            dw_nucleo._idle(self.root, self.entry, "db")
        except ValueError as exc:
            self.fail(f"sin detener al dev con recibo entregado: {exc}")

        self.puerto.desconocida = False
        self.puerto.no_observable = True
        try:
            dw_nucleo._idle(self.root, self.entry, "db")
        except ValueError as exc:
            self.fail(f"sin detener al dev con recibo entregado: {exc}")
        self.assertEqual(self.interrupciones, [])

    def avanzar_worktree(self):
        (Path(self.workdir) / "otro.txt").write_text("sigue trabajando\n")
        _git(self.workdir, "add", "otro.txt")
        _git(self.workdir, "commit", "-qm", "avance")

    def test_head_movido_sigue_bloqueando(self):
        self.recibo()
        self.avanzar_worktree()
        with self.assertRaisesRegex(ValueError, "terminada/idle"):
            dw_nucleo._idle(self.root, self.entry, "db")
        self.assertEqual(self.interrupciones, [])

    def test_sin_recibo_sigue_bloqueando(self):
        with self.assertRaisesRegex(ValueError, "terminada/idle"):
            dw_nucleo._idle(self.root, self.entry, "db")
        self.assertEqual(self.interrupciones, [])

    def test_los_puntos_de_cierre_heredan_la_regla(self):
        self.recibo(status="verified", verified=self.sha)
        with mock.patch.object(dw_cierre, "_entry", return_value=self.entry):
            # `_idle` pasa y `close` falla después en la comprobación de main:
            # si la sesión aún bloqueara, el mensaje sería «terminada/idle».
            with self.assertRaisesRegex(ValueError, "--integrado .* no está en origin/main"):
                dw_cierre.close(self.root, self.ID, self.sha, "db")
        self.assertEqual(self.interrupciones, ["ses_x"])

    def test_integrate_no_tiene_rama_propia(self):
        codigo = inspect.getsource(dw_lineas.integrate)
        self.assertEqual(codigo.count("_idle("), 1)
        self.assertNotIn("_detener", codigo)
        self.assertNotIn("estado", codigo)
        self.assertNotIn("interrumpir", codigo)


if __name__ == "__main__":
    unittest.main()
