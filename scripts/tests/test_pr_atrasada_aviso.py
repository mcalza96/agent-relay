"""PR-ATRASADA-AVISO · el aviso «PR listo» dice que una PR atrasada sin conflicto se firma.

Candados del ticket (scripts/dw/registro.py, solo el texto del aviso):
- Rojo sin el fix: el aviso de una PR registrada con el head atrasado y sin
  conflicto contiene «atrasada sin conflicto: firma; mergear la integra
  (regate incremental si hay solape). No pidas sincronizar.»
- Con el head al día, el aviso no contiene esa línea.
- Con conflicto, tampoco (la condición exige «sin conflicto»).

Todo con dobles salvo git local: `inbox.send` y
`pr_watch._already_delivered` son falsos; reales son `_avisar_pr_al_po`,
`_linea_atrasada_sin_conflicto` y `git merge-tree` sobre un repo temporal.
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from integracion import integracion  # noqa: E402
from dw import registro as dw_registro  # noqa: E402
import inbox  # noqa: E402
import pr_watch  # noqa: E402

LINEA = ("atrasada sin conflicto: firma; mergear la integra "
         "(regate incremental si hay solape). No pidas sincronizar.")


def _git(project: Path, *args: str) -> str:
    proc = subprocess.run(["git", "-C", str(project), *args],
                          capture_output=True, text=True)
    assert proc.returncode == 0, f"git {args}: {proc.stderr.strip()}"
    return proc.stdout.strip()


def _commit(project: Path, nombre: str, contenido: str) -> str:
    (project / nombre).write_text(contenido, encoding="utf-8")
    _git(project, "add", nombre)
    _git(project, "commit", "-q", "-m", nombre)
    return _git(project, "rev-parse", "HEAD")


@integracion
class PrAtrasadaAvisoTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.project = base / "app"
        self.project.mkdir()
        _git(self.project, "init", "-q")
        _git(self.project, "config", "user.email", "t@t.t")
        _git(self.project, "config", "user.name", "t")
        (self.project / ".scrum.toml").write_text(
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        _git(self.project, "add", ".scrum.toml")
        _git(self.project, "commit", "-q", "-m", "config")
        self.rama = _git(self.project, "rev-parse", "--abbrev-ref", "HEAD")

    def _entry(self):
        return {"id": "AVISO--PM-x--001", "project": str(self.project),
                "branch": "dev/AVISO--PM-x--001", "base": "0" * 40,
                "gestion": str(self.gestion), "directory": "/wt",
                "session": "ses-1", "ticket": "AVISO-1", "pm": "PM-x"}

    def _avisar(self, head: str):
        vistos = []
        data = {"pr_repo": "owner/app", "pr": 99, "pr_head": head}
        with patch.object(pr_watch, "_already_delivered", return_value=False), \
                patch.object(inbox, "send",
                             side_effect=lambda r, to, s, x: vistos.append((to, x)) or f"M-{len(vistos)}"):
            mid = dw_registro._avisar_pr_al_po(str(self.root), self._entry(), data)
        self.assertIsNotNone(mid)
        return " ".join(x for _, x in vistos)

    def test_head_atrasado_sin_conflicto_agrega_la_linea(self):
        _commit(self.project, "base.txt", "base")
        _git(self.project, "checkout", "-q", "-b", "feature")
        head = _commit(self.project, "nuevo.txt", "head")
        _git(self.project, "checkout", "-q", self.rama)
        main = _commit(self.project, "otro.txt", "main")
        _git(self.project, "update-ref", "refs/remotes/origin/main", main)
        self.assertIn(LINEA, self._avisar(head))

    def test_head_al_dia_no_cambia_el_aviso(self):
        _commit(self.project, "base.txt", "base")
        _git(self.project, "checkout", "-q", "-b", "feature")
        head = _commit(self.project, "nuevo.txt", "head")
        _git(self.project, "update-ref", "refs/remotes/origin/main", head)
        self.assertNotIn(LINEA, self._avisar(head))

    def test_head_atrasado_con_conflicto_no_agrega_la_linea(self):
        _commit(self.project, "f.txt", "base")
        _git(self.project, "checkout", "-q", "-b", "feature")
        head = _commit(self.project, "f.txt", "head")
        _git(self.project, "checkout", "-q", self.rama)
        main = _commit(self.project, "f.txt", "main-distinto")
        _git(self.project, "update-ref", "refs/remotes/origin/main", main)
        self.assertNotIn(LINEA, self._avisar(head))

    def test_sin_origin_main_no_cambia_el_aviso(self):
        head = _commit(self.project, "solo.txt", "solo")
        self.assertNotIn(LINEA, self._avisar(head))


if __name__ == "__main__":
    unittest.main()
