"""FIRMA-DELTA lock: a signature survives a sync when the merged tree matches.

RUST-61 R4 restore: only `test_no_escribe_filas_nuevas_en_aprobaciones_jsonl`
and `test_e2e_herencia_y_seguridad` come back. The other five unit tests map to
the decision tests in `crates/relay-engine/tests/firmar.rs` (`Replacement:` in
the commit); the `misma = false` branch is covered by the new
`arbol_distinto_no_hereda_aunque_haya_firmas`.
"""
import json
from pathlib import Path
import shutil
import sys
import tempfile
import unittest
from unittest import mock

import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from integracion import integracion  # noqa: E402
from worktree import approvals as aprobaciones; from gate import merge_row as fila_merge  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True
PR = 7
HEREDADA = "heredada de {} (mismo árbol fusionado)"

# SHAs fijos de 40 hex para los unitarios puros (el doble de mesma_fusion solo
# compara igualdad, igual que el cálculo real).
SHA_A = "a" * 40
SHA_B = "b" * 40


def ejecutar(repo: Path, *args: str) -> str:
    """Git del fixture, nunca `subprocess` ni un helper llamado `git` (T1)."""
    return worktree_fixture.repo_base.ejecutar(repo, *args)


def arma_proyecto(base: Path) -> tuple[Path, Path]:
    """Proyecto + gestión temporales con el .scrum.toml del candado."""
    project = base / "app"
    project.mkdir()
    gestion = base / "gestion"
    config_local(project).write_text(
        f'gestion = "{gestion}"\nmerge_autoriza = ["po", "tecnica"]\n',
        encoding="utf-8",
    )
    return project, gestion


def firmar(gestion: Path, sha: str, *roles: str) -> Path:
    path = gestion / ".sesiones/aprobaciones.jsonl"
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8") as f:
        for rol in roles:
            f.write(json.dumps({"pr": PR, "sha": sha, "por": rol}) + "\n")
    return path


@integracion
@lento('reaches the binary: exigir inherits via merged tree (request.sign)')
class FirmaDeltaPuro(unittest.TestCase):
    """Unitarios puros: mesma_fusion es un doble (sin git), solo E/S (≤10 ms)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project, self.gestion = arma_proyecto(base)
        self.raiz = base / "root"
        self.raiz.mkdir()
        self.mapa = {SHA_A: "arbol-igual", SHA_B: "arbol-igual"}
        parche = mock.patch.object(
            fila_merge, "misma_fusion",
            side_effect=lambda _p, a, b, main=None: self.mapa.get(a) == self.mapa.get(b))
        parche.start()
        self.addCleanup(parche.stop)

    def test_no_escribe_filas_nuevas_en_aprobaciones_jsonl(self):
        path = firmar(self.gestion, SHA_A, "po", "tecnica")
        antes = path.read_text(encoding="utf-8")
        aprobaciones.exigir(str(self.project), str(self.raiz), PR, SHA_B)
        self.assertEqual(path.read_text(encoding="utf-8"), antes)


@integracion
@lento('git real: commits y rebase en plantilla de repositorio por clase')
class FirmaDeltaE2e(unittest.TestCase):
    """Cableado real con git (1 e2e): plantilla por clase, copia por test."""

    @classmethod
    def setUpClass(cls):
        cls.plantilla = Path(tempfile.mkdtemp(prefix="firmadelta-plantilla-"))
        cls.sha_a, cls.sha_b = cls._repo(cls.plantilla)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(str(cls.plantilla), ignore_errors=True)

    @classmethod
    def _repo(cls, base: Path) -> tuple[str, str]:
        project = base / "app"
        project.mkdir()
        ejecutar(project, "init", "-q", "-b", "main")
        ejecutar(project, "config", "user.email", "dev@example.test")
        ejecutar(project, "config", "user.name", "Dev")
        (project / "base.txt").write_text("base\n", encoding="utf-8")
        ejecutar(project, "add", ".")
        ejecutar(project, "commit", "-q", "-m", "base")
        ejecutar(project, "update-ref", "refs/remotes/origin/main", "HEAD")

        ejecutar(project, "checkout", "-q", "-b", "feature")
        (project / "delta.txt").write_text("linea 1\nlinea 2\n", encoding="utf-8")
        ejecutar(project, "add", ".")
        ejecutar(project, "commit", "-q", "-m", "delta")
        sha_a = ejecutar(project, "rev-parse", "HEAD")

        # main avanza; la PR se sincroniza con rebase: el delta contra el
        # merge-base queda línea a línea idéntico, pero el head cambia.
        ejecutar(project, "checkout", "-q", "main")
        (project / "main.txt").write_text("avance de main\n", encoding="utf-8")
        ejecutar(project, "add", ".")
        ejecutar(project, "commit", "-q", "-m", "avance main")
        ejecutar(project, "update-ref", "refs/remotes/origin/main", "HEAD")
        ejecutar(project, "checkout", "-q", "feature")
        ejecutar(project, "rebase", "-q", "main")
        sha_b = ejecutar(project, "rev-parse", "HEAD")
        assert sha_a != sha_b
        # El fixture es válido: las dos fusiones con main dan el mismo árbol.
        assert fila_merge.misma_fusion(str(project), sha_a, sha_b)
        return sha_a, sha_b

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        shutil.copytree(str(self.plantilla / "app"), str(self.project),
                        symlinks=True)
        self.gestion = base / "gestion"
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n',
            encoding="utf-8",
        )
        self.raiz = base / "root"
        self.raiz.mkdir()

    def test_e2e_herencia_y_seguridad(self):
        # Herencia con mismo delta: la firma sobre A autoriza B.
        firmar(self.gestion, self.sha_a, "po", "tecnica")
        filas = aprobaciones.exigir(str(self.project), str(self.raiz),
                                    PR, self.sha_b) or []
        self.assertEqual({f["por"] for f in filas}, {"po", "tecnica"})
        for fila in filas:
            self.assertEqual(fila["sha"], self.sha_a)
            self.assertIn(HEREDADA.format(self.sha_a[:12]), fila.get("heredada", ""))
        # Seguridad: una línea más en el delta cambia el árbol fusionado y NO hereda.
        (self.project / "delta.txt").write_text(
            "linea 1\nlinea 2\nlinea 3\n", encoding="utf-8")
        ejecutar(self.project, "add", ".")
        ejecutar(self.project, "commit", "-q", "-m", "una línea más")
        sha_c = ejecutar(self.project, "rev-parse", "HEAD")
        self.assertFalse(fila_merge.misma_fusion(str(self.project), self.sha_a, sha_c))
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones"):
            aprobaciones.exigir(str(self.project), str(self.raiz), PR, sha_c)


if __name__ == "__main__":
    unittest.main()
