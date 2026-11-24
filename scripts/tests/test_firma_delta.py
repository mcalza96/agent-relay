"""Candado FIRMA-DELTA: la firma sobrevive a una sincronización si el delta es idéntico.

- Rojo sin el fix: PR firmada sobre A, sincronizada con main en B (mismo delta),
  hoy falla con «faltan aprobaciones»; con el fix pasa y la fila usada dice
  `heredada de <sha12> (patch-id igual)`.
- Seguridad: una línea más en el delta cambia el patch-id y NO hereda.
- Rol: una firma de técnica heredada no cubre la de PO, ni al revés.
- No se escribe ninguna fila nueva en aprobaciones.jsonl.

Reparto (TESTS-DEUDA-GLOBALES): los 6 unitarios son puros (sin git: el
patch-id se sustituye por un doble y solo hay E/S de archivos, ≤10 ms); el
cableado real con git vive en 1 e2e (`test_e2e_*`, con `integracion`) que
comparte un repo plantilla por clase y copia por test.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from integracion import integracion  # noqa: E402
from dw import aprobaciones  # noqa: E402

CANDADO_GLOBAL = True
PR = 7
HEREDADA = "heredada de {} (patch-id igual)"

# SHAs fijos de 40 hex para los unitarios puros (el doble de patch-id solo
# compara igualdad, igual que el cálculo real).
SHA_A = "a" * 40
SHA_B = "b" * 40


def git(repo: Path, *args: str) -> str:
    resultado = subprocess.run(["git", "-C", str(repo), *args],
                               capture_output=True, text=True)
    if resultado.returncode:
        raise AssertionError(f"git {' '.join(args)}: {resultado.stderr.strip()}")
    return resultado.stdout.strip()


def arma_proyecto(base: Path) -> tuple[Path, Path]:
    """Proyecto + gestión temporales con el .scrum.toml del candado."""
    project = base / "app"
    project.mkdir()
    gestion = base / "gestion"
    (project / ".scrum.toml").write_text(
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


class FirmaDeltaPuro(unittest.TestCase):
    """Unitarios puros: el patch-id es un doble (sin git), solo E/S (≤10 ms)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project, self.gestion = arma_proyecto(base)
        self.raiz = base / "root"
        self.raiz.mkdir()
        self.mapa = {SHA_A: "pid-igual", SHA_B: "pid-igual"}
        parche = mock.patch.object(aprobaciones, "_patch_id",
                                    side_effect=lambda project, sha: self.mapa.get(sha))
        parche.start()
        self.addCleanup(parche.stop)

    def test_herencia_mismo_delta_autoriza_B(self):
        firmar(self.gestion, SHA_A, "po", "tecnica")
        filas = aprobaciones.exigir(str(self.project), str(self.raiz), PR, SHA_B) or []
        self.assertEqual({f["por"] for f in filas}, {"po", "tecnica"})
        for fila in filas:
            self.assertEqual(fila["sha"], SHA_A)
            self.assertIn(HEREDADA.format(SHA_A[:12]), fila.get("heredada", ""))

    def test_seguridad_delta_distinto_no_hereda(self):
        self.mapa[SHA_B] = "pid-distinto"
        firmar(self.gestion, SHA_A, "po", "tecnica")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones"):
            aprobaciones.exigir(str(self.project), str(self.raiz), PR, SHA_B)

    def test_rol_tecnica_heredada_no_cubre_po(self):
        firmar(self.gestion, SHA_A, "tecnica")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones po") as ctx:
            aprobaciones.exigir(str(self.project), str(self.raiz), PR, SHA_B)
        self.assertNotIn("tecnica", str(ctx.exception))

    def test_mensaje_de_exigir_dice_sha_de_origen(self):
        firmar(self.gestion, SHA_A, "po")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones tecnica") as ctx:
            aprobaciones.exigir(str(self.project), str(self.raiz), PR, SHA_B)
        self.assertIn(HEREDADA.format(SHA_A[:12]), str(ctx.exception))

    def test_no_escribe_filas_nuevas_en_aprobaciones_jsonl(self):
        path = firmar(self.gestion, SHA_A, "po", "tecnica")
        antes = path.read_text(encoding="utf-8")
        aprobaciones.exigir(str(self.project), str(self.raiz), PR, SHA_B)
        self.assertEqual(path.read_text(encoding="utf-8"), antes)

    def test_firma_exacta_sigue_valiendo(self):
        firmar(self.gestion, SHA_B, "po", "tecnica")
        filas = aprobaciones.exigir(str(self.project), str(self.raiz), PR, SHA_B) or []
        self.assertEqual({f["por"] for f in filas}, {"po", "tecnica"})
        self.assertTrue(all(not f.get("heredada") for f in filas))


@integracion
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
        git(project, "init", "-q", "-b", "main")
        git(project, "config", "user.email", "dev@example.test")
        git(project, "config", "user.name", "Dev")
        (project / "base.txt").write_text("base\n", encoding="utf-8")
        git(project, "add", ".")
        git(project, "commit", "-q", "-m", "base")
        git(project, "update-ref", "refs/remotes/origin/main", "HEAD")

        git(project, "checkout", "-q", "-b", "feature")
        (project / "delta.txt").write_text("linea 1\nlinea 2\n", encoding="utf-8")
        git(project, "add", ".")
        git(project, "commit", "-q", "-m", "delta")
        sha_a = git(project, "rev-parse", "HEAD")

        # main avanza; la PR se sincroniza con rebase: el delta contra el
        # merge-base queda línea a línea idéntico, pero el head cambia.
        git(project, "checkout", "-q", "main")
        (project / "main.txt").write_text("avance de main\n", encoding="utf-8")
        git(project, "add", ".")
        git(project, "commit", "-q", "-m", "avance main")
        git(project, "update-ref", "refs/remotes/origin/main", "HEAD")
        git(project, "checkout", "-q", "feature")
        git(project, "rebase", "-q", "main")
        sha_b = git(project, "rev-parse", "HEAD")
        assert sha_a != sha_b
        # El fixture es válido: el patch-id calculado por el test es el mismo.
        assert cls.patch_id(project, sha_a) == cls.patch_id(project, sha_b)
        return sha_a, sha_b

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        shutil.copytree(str(self.plantilla / "app"), str(self.project),
                        symlinks=True)
        self.gestion = base / "gestion"
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n',
            encoding="utf-8",
        )
        self.raiz = base / "root"
        self.raiz.mkdir()

    @staticmethod
    def patch_id(project: Path, sha: str) -> str:
        """Cálculo independiente (del test) del diseño del ticket."""
        base = git(project, "merge-base", "origin/main", sha)
        diff = git(project, "diff", base, sha)
        r = subprocess.run(["git", "patch-id", "--stable"], input=diff,
                           capture_output=True, text=True)
        assert r.returncode == 0, r.stderr
        return r.stdout.split()[0]

    def test_e2e_herencia_y_seguridad(self):
        # Herencia con mismo delta: la firma sobre A autoriza B.
        firmar(self.gestion, self.sha_a, "po", "tecnica")
        filas = aprobaciones.exigir(str(self.project), str(self.raiz),
                                    PR, self.sha_b) or []
        self.assertEqual({f["por"] for f in filas}, {"po", "tecnica"})
        for fila in filas:
            self.assertEqual(fila["sha"], self.sha_a)
            self.assertIn(HEREDADA.format(self.sha_a[:12]), fila.get("heredada", ""))
        # Seguridad: una línea más en el delta cambia el patch-id y NO hereda.
        (self.project / "delta.txt").write_text(
            "linea 1\nlinea 2\nlinea 3\n", encoding="utf-8")
        git(self.project, "add", ".")
        git(self.project, "commit", "-q", "-m", "una línea más")
        sha_c = git(self.project, "rev-parse", "HEAD")
        self.assertNotEqual(self.patch_id(self.project, self.sha_a),
                            self.patch_id(self.project, sha_c))
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones"):
            aprobaciones.exigir(str(self.project), str(self.raiz), PR, sha_c)


if __name__ == "__main__":
    unittest.main()
