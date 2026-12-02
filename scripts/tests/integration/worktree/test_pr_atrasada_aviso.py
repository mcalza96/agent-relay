"""PR-ATRASADA-AVISO · el aviso «PR listo» ya no habla de PR atrasada (REGISTRO-SIN-SUITE).

Mergear siempre prueba la fusión con main (no hay regate ni vía sin suite), así
que el aviso no necesita decir cómo se integra una PR atrasada. Los nombres de
los tests se conservan porque `frontera.txt` los lista; cada uno fija que el
aviso no trae la línea vieja, con la PR al día, atrasada, en conflicto o sin
origin/main.

Todo con dobles salvo git local: `inbox.send` y `pr_watch._already_delivered`
son falsos; real es `_avisar_pr_al_po` sobre un repo temporal.
"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from integracion import integracion  # noqa: E402
from worktree import register as dw_registro  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

LINEA = ("atrasada sin conflicto: firma; mergear la integra "
         "(regate incremental si hay solape). No pidas sincronizar.")


def ejecutar(project: Path, *args: str) -> str:
    """Git del fixture, nunca `subprocess` ni un helper llamado `git` (T1)."""
    return worktree_fixture.repo_base.ejecutar(project, *args)


def _commit(project: Path, nombre: str, contenido: str) -> str:
    (project / nombre).write_text(contenido, encoding="utf-8")
    ejecutar(project, "add", nombre)
    ejecutar(project, "commit", "-q", "-m", nombre)
    return ejecutar(project, "rev-parse", "HEAD")


@integracion
@worktree_fixture.lento('git real con origin/main atrasado y avisos sobre repositorio temporal')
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
        worktree_fixture.repo_base.clonar(self.project)
        config_local(self.project).write_text(
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        ejecutar(self.project, "add", ".agent-relay/local.toml")
        ejecutar(self.project, "commit", "-q", "-m", "config")
        self.rama = ejecutar(self.project, "rev-parse", "--abbrev-ref", "HEAD")

    def _entry(self):
        return {"id": "AVISO--PM-x--001", "project": str(self.project),
                "branch": "dev/AVISO--PM-x--001", "base": "0" * 40,
                "gestion": str(self.gestion), "directory": "/wt",
                "session": "ses-1", "ticket": "AVISO-1", "pm": "PM-x"}

    def _avisar(self, head: str):
        vistos = []
        data = {"pr_repo": "owner/app", "pr": 99, "pr_head": head}
        # La prefirma no es lo que se prueba aquí (tiene test_prefirma): desde
        # PREFIRMA-BASE-MAIN mide contra origin/main y el caso «en conflicto»
        # la devolvería al PM antes del aviso cuya línea se revisa.
        sin_prefirma = {"ok": True, "detalles": [], "devoluciones": [], "avisos": []}
        with patch.object(pr_watch, "_already_delivered", return_value=False), \
                patch.object(aprobaciones, "prefirma_de_pr", return_value=sin_prefirma), \
                patch.object(inbox, "send",
                             side_effect=lambda r, to, s, x: vistos.append((to, x)) or f"M-{len(vistos)}"):
            mid = dw_registro._avisar_pr_al_po(str(self.root), self._entry(), data)
        self.assertIsNotNone(mid)
        return " ".join(x for _, x in vistos)

    def test_head_atrasado_sin_conflicto_agrega_la_linea(self):
        # Nombre histórico: ya no agrega la línea.
        _commit(self.project, "base.txt", "base")
        ejecutar(self.project, "checkout", "-q", "-b", "feature")
        head = _commit(self.project, "nuevo.txt", "head")
        ejecutar(self.project, "checkout", "-q", self.rama)
        main = _commit(self.project, "otro.txt", "main")
        ejecutar(self.project, "update-ref", "refs/remotes/origin/main", main)
        self.assertNotIn(LINEA, self._avisar(head))

    def test_head_al_dia_no_cambia_el_aviso(self):
        _commit(self.project, "base.txt", "base")
        ejecutar(self.project, "checkout", "-q", "-b", "feature")
        head = _commit(self.project, "nuevo.txt", "head")
        ejecutar(self.project, "update-ref", "refs/remotes/origin/main", head)
        self.assertNotIn(LINEA, self._avisar(head))

    def test_head_atrasado_con_conflicto_no_agrega_la_linea(self):
        _commit(self.project, "f.txt", "base")
        ejecutar(self.project, "checkout", "-q", "-b", "feature")
        head = _commit(self.project, "f.txt", "head")
        ejecutar(self.project, "checkout", "-q", self.rama)
        main = _commit(self.project, "f.txt", "main-distinto")
        ejecutar(self.project, "update-ref", "refs/remotes/origin/main", main)
        self.assertNotIn(LINEA, self._avisar(head))

    def test_sin_origin_main_no_cambia_el_aviso(self):
        head = _commit(self.project, "solo.txt", "solo")
        self.assertNotIn(LINEA, self._avisar(head))


if __name__ == "__main__":
    unittest.main()
