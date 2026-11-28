"""INTEGRAR-DETIENE-DEV: `integrate` detiene al dev entregado y luego integra.

Candados (decisión del dueño 2026-11-27, fila 4 de BUGS-PRE-REFACTOR):

1. Recibo `delivered`, worktree limpio en el `commit` del recibo y sesión
   `ocupada`: `integrar` interrumpe por el puerto UNA vez y deja la entrega
   integrada en la línea (`linea_integrada` escrito). Rojo en el main base:
   «la sesión no está observada como terminada/idle».
2. Worktree con un archivo rastreado modificado: rechaza y NO interrumpe.
3. Recibo sin `delivered`: rechaza y NO interrumpe.

Doble del puerto (`harness.cargar`) como en `test_descartar_detiene_dev.py`;
el git, los worktrees, el recibo y la línea son reales (git local, sin red).
"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

AQUI = Path(__file__).resolve().parent
sys.path.insert(0, str(AQUI.parent))

from dw import lineas as dw_lineas  # noqa: E402
from dw import nucleo as dw_nucleo  # noqa: E402
import harness  # noqa: E402
import inbox  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _git(repo, *args):
    return subprocess.run(["git", "-C", str(repo), *args],
                          capture_output=True, text=True, check=True).stdout.strip()


class _Puerto:
    """Doble del puerto: `estado` e `interrumpir` sobre un dict de estados."""

    def __init__(self, estados, interrupciones):
        self.estados = estados
        self.interrupciones = interrupciones

    def estado(self, sid):
        return {"estado": self.estados[sid]}

    def interrumpir(self, sid):
        self.interrupciones.append(sid)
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
@lento('git real: worktree de entrega, worktree de línea y merge --no-ff')
class IntegrarDetieneDevTest(unittest.TestCase):
    ID = "T-DET--PM-test--001"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name).resolve()
        self.root = str(self.base / "inbox")
        (self.base / "inbox" / ".lanzar").mkdir(parents=True)
        (self.base / "inbox" / ".lineas").mkdir()
        self.gestion = str(self.base / "gestion")
        Path(self.gestion).mkdir()

        self.project = self.base / "app"
        self.project.mkdir()
        _git(self.project, "init", "-q", "-b", "main")
        _git(self.project, "config", "user.email", "t@example.test")
        _git(self.project, "config", "user.name", "T")
        (self.project / "base.txt").write_text("base\n")
        _git(self.project, "add", ".")
        _git(self.project, "commit", "-qm", "base")
        self.main = _git(self.project, "rev-parse", "HEAD")

        self.workdir = str(self.base / "wt")
        _git(self.project, "worktree", "add", "-b", f"dev/{self.ID}", self.workdir, self.main)
        (Path(self.workdir) / "entrega.txt").write_text("entrega\n")
        _git(self.workdir, "add", "entrega.txt")
        _git(self.workdir, "commit", "-qm", "entrega")
        self.sha = _git(self.workdir, "rev-parse", "HEAD")

        self.linea_dir = str(self.base / "linea-n")
        _git(self.project, "worktree", "add", "-b", "pm/n", self.linea_dir, self.main)
        self.linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                      "project": str(self.project), "branch": "pm/n", "base": self.main,
                      "gestion": self.gestion, "directory": self.linea_dir, "status": "open"}
        (Path(self.base / "inbox" / ".lineas" / "n.json").write_text(json.dumps(self.linea)))
        gitdir = _git(self.linea_dir, "rev-parse", "--absolute-git-dir")
        Path(gitdir, dw_nucleo.MARKER).write_text(json.dumps(self.linea) + "\n")

        self.entry = {"id": self.ID, "project": str(self.project), "ticket": "T-DET",
                      "pm": "PM-test", "session": "ses_x", "harness": "falso",
                      "gestion": self.gestion, "directory": self.workdir,
                      "branch": f"dev/{self.ID}", "base": self.main, "linea": "n"}
        self.recibo(self.sha, "delivered")

        self.estados = {"ses_x": "ocupada"}
        self.interrupciones = []
        self.puerto = _Puerto(self.estados, self.interrupciones)
        patched = []
        patched.append(mock.patch.object(harness, "cargar",
                                         return_value=_Cargador(self.puerto)))
        patched.append(mock.patch.object(dw_lineas, "_entry", return_value=self.entry))
        for p in patched:
            p.start()
        self.addCleanup(lambda: [p.stop() for p in patched])
        self.addCleanup(self.tmp.cleanup)

    def recibo(self, sha, status):
        data = {k: self.entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(commit=sha, status=status, linea="n")
        inbox.write_request(str(dw_nucleo.receipt(self.root, self.ID)), data)
        return data

    def integrar(self):
        return dw_lineas.integrate(self.root, self.ID, "db")

    def guardado(self):
        return json.loads(dw_nucleo.receipt(self.root, self.ID).read_text())

    def test_integra_tras_detener(self):
        data = self.integrar()
        self.assertEqual(self.interrupciones, ["ses_x"])
        self.assertEqual(self.estados["ses_x"], "inactiva")
        head = self.guardado()["linea_integrada"]
        self.assertEqual(data["linea_integrada"], head)
        self.assertTrue(dw_nucleo._ancestor(self.project, self.sha, head))

    def test_sin_entrega_commiteada_no_detiene(self):
        (Path(self.workdir) / "entrega.txt").write_text("cambio sin commitear\n")
        with self.assertRaisesRegex(ValueError, "terminada/idle|worktree tiene cambios"):
            self.integrar()
        self.assertEqual(self.interrupciones, [])
        self.assertEqual(self.estados["ses_x"], "ocupada")
        self.assertEqual(self.guardado()["status"], "delivered")
        self.assertNotIn("linea_integrada", self.guardado())

    def test_sin_delivered_no_detiene(self):
        self.recibo(self.sha, "verified")
        with self.assertRaisesRegex(ValueError, "solo una entrega pendiente"):
            self.integrar()
        self.assertEqual(self.interrupciones, [])
        self.assertEqual(self.estados["ses_x"], "ocupada")
        self.assertNotIn("linea_integrada", self.guardado())


if __name__ == "__main__":
    unittest.main()
