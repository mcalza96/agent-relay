"""CANDADOS-REGISTRO-MAIN · registrar-pr mide los borrados contra origin/main.

Un retry (o una PR sincronizada) tiene en el recibo la base del fork viejo:
`merge-base(base_vieja, head)` incluye lo que la sincronización trajo de main y
cuenta su reescritura como aserción borrada. Igual que `prefirma_de_pr`, los
borrados se miden contra origin/main cuando el repo la tiene; si no, contra la
base del recibo. Un borrado propio de la PR sigue pidiendo `--candados-ok`.

Todo con repositorios git temporales: reales son `_avisar_pr_al_po`, `candados`
y `git`; falsos son `pr_watch`, la prefirma y `ruteo.enviar`.
"""
import sys
import shutil
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from integracion import integracion  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import approvals as aprobaciones  # noqa: E402
from worktree.register import _avisar_pr_al_po  # noqa: E402
import worktree_fixture  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

TEST_A = "def test_a():\n    assert x == 1\n    assert y > 0\n"
TEST_B = "def test_b():\n    assert z == 2\n"
TEST_NUEVO = "def test_nuevo():\n    assert n == 3\n"
PR = 933


def ejecutar(project: Path, *args: str) -> str:
    """Git del fixture, nunca `subprocess` ni un helper llamado `git` (T1)."""
    return worktree_fixture.repo_base.ejecutar(project, *args)


def commit(project: Path, ruta: str, texto: str, mensaje: str) -> str:
    destino = project / ruta
    destino.parent.mkdir(parents=True, exist_ok=True)
    destino.write_text(texto, encoding="utf-8")
    ejecutar(project, "add", ruta)
    ejecutar(project, "-c", "user.name=t", "-c", "user.email=t",
             "commit", "-qm", mensaje)
    return ejecutar(project, "rev-parse", "HEAD")


@integracion
@worktree_fixture.lento('git real: merge-base contra origin/main en _avisar_pr_al_po')
class CandadosRegistroMainTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Una sola plantilla (clon + config); cada test copia su árbol.
        cls._base_tmp = tempfile.TemporaryDirectory()
        base = Path(cls._base_tmp.name)
        (base / "gestion" / "inbox" / ".lanzar").mkdir(parents=True)
        project = base / "app"
        project.mkdir()
        worktree_fixture.repo_base.clonar(project)
        config_local(project).write_text(
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        ejecutar(project, "add", ".agent-relay/local.toml")
        ejecutar(project, "-c", "user.name=t", "-c", "user.email=t",
                 "commit", "-qm", "config")
        cls._base_rama = ejecutar(project, "rev-parse", "--abbrev-ref", "HEAD")

    @classmethod
    def tearDownClass(cls):
        cls._base_tmp.cleanup()

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        for hijo in Path(self._base_tmp.name).iterdir():
            destino = base / hijo.name
            if hijo.is_dir():
                shutil.copytree(hijo, destino, symlinks=True)
            else:
                shutil.copy2(hijo, destino)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        self.project = base / "app"
        self.rama_main = self._base_rama

    def _entry(self, base: str) -> dict:
        return {"id": "CRM--PM-x--001", "project": str(self.project),
                "branch": "dev/CRM--PM-x--001", "base": base,
                "gestion": str(self.gestion), "directory": "/wt",
                "session": "ses-1", "ticket": "CRM-1", "pm": "PM-x"}

    def _avisar(self, entry: dict, head: str) -> list:
        vistos = []
        data = {"pr_repo": "owner/app", "pr": PR, "pr_head": head}
        sin_prefirma = {"ok": True, "detalles": [], "devoluciones": [], "avisos": []}

        def enviar(root, clase, remitente, texto, **kw):
            vistos.append((clase, texto, kw))
            return f"M-{len(vistos)}"

        with patch.object(pr_watch, "_already_delivered", return_value=False), \
                patch.object(aprobaciones, "prefirma_de_pr", return_value=sin_prefirma), \
                patch.object(ruteo, "enviar", side_effect=enviar):
            _avisar_pr_al_po(str(self.root), entry, data)
        return vistos

    def _sincronizada(self):
        """main1; main2 reescribe un assert en otro test; PR sin borrar nada."""
        main1 = commit(self.project, "scripts/tests/test_a.py", TEST_A, "main1 test_a")
        main1 = commit(self.project, "scripts/tests/test_b.py", TEST_B, "main1 test_b")
        ejecutar(self.project, "checkout", "-q", "-b", "pr")
        commit(self.project, "scripts/tests/test_nuevo.py", TEST_NUEVO, "PR agrega test")
        ejecutar(self.project, "checkout", "-q", self.rama_main)
        main2 = commit(self.project, "scripts/tests/test_b.py",
                       TEST_B.replace("assert z == 2", "assert z != 0"),
                       "main2 reescribe assert en otro test")
        ejecutar(self.project, "update-ref", "refs/remotes/origin/main", main2)
        ejecutar(self.project, "checkout", "-q", "pr")
        ejecutar(self.project, "-c", "user.name=t", "-c", "user.email=t",
                 "merge", "-q", "-m", "sync con main", self.rama_main)
        return main1, main2, ejecutar(self.project, "rev-parse", "HEAD")

    def _borrado_propio(self):
        """main1 = origin/main; la PR borra un assert de verdad."""
        main1 = commit(self.project, "scripts/tests/test_a.py", TEST_A, "main1 test_a")
        ejecutar(self.project, "update-ref", "refs/remotes/origin/main", main1)
        ejecutar(self.project, "checkout", "-q", "-b", "pr")
        commit(self.project, "scripts/tests/test_a.py",
               TEST_A.replace("    assert y > 0\n", ""), "PR borra aserción propia")
        return main1, ejecutar(self.project, "rev-parse", "HEAD")

    def test_reescritura_de_main_tras_sync_no_pide_candados(self):
        main1, _main2, head = self._sincronizada()
        vistos = self._avisar(self._entry(main1), head)
        encargos = [(clase, texto, kw) for clase, texto, kw in vistos
                    if clase == "tecnico" and "--pide candados-ok" in texto]
        self.assertEqual(encargos, [],
                         "lo que trajo main no lo borra la PR: no debe haber encargo")

    def test_borrado_propio_de_la_pr_si_pide_candados(self):
        main1, head = self._borrado_propio()
        vistos = self._avisar(self._entry(main1), head)
        encargos = [(clase, texto, kw) for clase, texto, kw in vistos
                    if clase == "tecnico" and "--pide candados-ok" in texto]
        self.assertEqual(len(encargos), 1)
        self.assertIn("[encargo]", encargos[0][1])
        self.assertIn("--pide candados-ok", encargos[0][1])
        self.assertEqual(encargos[0][2]["head"], head)


if __name__ == "__main__":
    unittest.main()
