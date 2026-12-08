"""DESCARTAR-DETIENE-DEV (R1): el PM detiene un dev vivo y lo descarta.

Candados:
1. Con la sesión ocupada, `descartar(..., detener=True)` interrumpe por el puerto
   UNA sola vez, relee el estado y descarta igual que siempre.
2. Sin `--detener`, la misma sesión ocupada sigue rechazando «no idle».
3. Con un puerto que declara `INTERRUMPIR` como no-soporta, `--detener` falla con
   mensaje claro y NO descarta.

Dobles en memoria para el puerto (`harness.cargar`) y `_entry`; el worktree, el
commit y el recibo son reales (git local, sin red ni gate).
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parent

from worktree import close as dw_cierre  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
import repo_base  # noqa: E402
import harness  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _git(repo, *args):
    return repo_base.ejecutar(repo, *args)


class _Puerto:
    """Doble del puerto: `estado` y `interrumpir` sobre un dict de estados."""

    def __init__(self, estados, interrupciones, sin_soporte=False):
        self.estados = estados
        self.interrupciones = interrupciones
        self.sin_soporte = sin_soporte

    def estado(self, sid):
        return {"estado": self.estados[sid]}

    def interrumpir(self, sid):
        self.interrupciones.append(sid)
        if self.sin_soporte:
            raise harness.NoSoportado("interrumpir requiere capacidad 'interrumpir'")
        if self.estados[sid] == "ocupada":
            self.estados[sid] = "inactiva"
            return True
        return False


class _Cargador:
    def __init__(self, puerto):
        self.puerto = puerto

    def crear(self, root):
        return self.puerto


@integracion
@lento('worktree y commit reales con git local: el descarte retira la rama y el worktree')
class DescartarDetieneTest(unittest.TestCase):
    ID = "T-9--PM-test--001"

    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="descartar-detiene-plantilla-")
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
        self.root = str(self.base / "gestion" / "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))

        self.project = self.base / "app"
        repo_base.clonar(self.project, origen=self.tpl_project)
        self.main = self.tpl_main
        config_local(self.project).write_text(f'gestion = "{self.base / "gestion"}"\n')

        # The launch's managed location (`lanzamiento::ubicacion`): the native discard checks it.
        self.workdir = str(self.base / ".scrum-worktrees" / "app" / self.ID)
        _git(self.project, "worktree", "add", "-b", f"dev/{self.ID}", self.workdir, self.main)
        (Path(self.workdir) / "entrega.txt").write_text("entrega\n")
        _git(self.workdir, "add", "entrega.txt")
        _git(self.workdir, "commit", "-qm", "entrega")
        self.sha = _git(self.workdir, "rev-parse", "HEAD")

        self.entry = {"id": self.ID, "project": str(self.project), "ticket": "T-9",
                      "pm": "PM-test", "session": "ses_x", "harness": "falso",
                      "gestion": str(self.base / "gestion"), "directory": self.workdir,
                      "branch": f"dev/{self.ID}", "base": self.main}
        meta = {k: self.entry[k] for k in ("id", "project", "branch", "base", "gestion", "directory")}
        gitdir = _git(self.workdir, "rev-parse", "--absolute-git-dir")
        Path(gitdir, dw_nucleo.MARKER).write_text(json.dumps(meta) + "\n")
        self.recibo().write_text(json.dumps(dict(
            {k: self.entry[k] for k in ("id", "project", "branch", "base", "gestion",
                                        "directory", "session")},
            commit=self.sha, status="delivered")))

        self.estados = {"ses_x": "ocupada"}
        self.interrupciones = []
        self.puerto = _Puerto(self.estados, self.interrupciones)
        self._harness = mock.patch.object(harness, "cargar",
                                          return_value=_Cargador(self.puerto))
        self._harness.start()
        (Path(self.root) / ".lanzar" / "log").write_text(json.dumps(self.entry) + "\n")

    def tearDown(self):
        self._harness.stop()
        self.tmp.cleanup()

    def recibo(self):
        return dw_nucleo.receipt(self.root, self.ID)

    def mover_head(self):
        # M-1036: deja el recibo `delivered` pero con el HEAD del worktree movido,
        # caso en el que MOTOR-IDLE-POR-RECIBO no aplica (el dev siguió trabajando).
        (Path(self.workdir) / "avance.txt").write_text("sigue trabajando\n")
        _git(self.workdir, "add", "avance.txt")
        _git(self.workdir, "commit", "-qm", "avance")

    def _descartar(self, detener):
        return dw_cierre.descartar(self.root, self.ID, "ya no va", "db", detener=detener)

    def test_ocupada_con_detener_descarta_e_interrumpe_una_sola_vez(self):
        resultado = self._descartar(True)
        self.assertEqual(resultado["status"], "descartado")
        self.assertEqual(self.interrupciones, ["ses_x"])
        self.assertEqual(self.estados["ses_x"], "inactiva")
        self.assertFalse(os.path.exists(self.workdir))
        guardado = json.loads(self.recibo().read_text())
        self.assertEqual((guardado["status"], guardado["motivo"]), ("descartado", "ya no va"))

    def test_sin_detener_sigue_rechazando_no_idle(self):
        self.mover_head()
        with self.assertRaisesRegex(ValueError, "terminada/idle"):
            self._descartar(False)
        self.assertEqual(self.interrupciones, [])
        self.assertEqual(self.estados["ses_x"], "ocupada")
        self.assertTrue(os.path.exists(self.workdir))
        self.assertEqual(json.loads(self.recibo().read_text())["status"], "delivered")

    def test_puerto_sin_interrumpir_falla_con_mensaje_y_no_descarta(self):
        self.puerto.sin_soporte = True
        with self.assertRaisesRegex(ValueError, "no se pudo detener la sesión ses_x.*repite"):
            self._descartar(True)
        self.assertEqual(self.interrupciones, ["ses_x"])
        self.assertTrue(os.path.exists(self.workdir))
        self.assertEqual(json.loads(self.recibo().read_text())["status"], "delivered")


if __name__ == "__main__":
    unittest.main()
