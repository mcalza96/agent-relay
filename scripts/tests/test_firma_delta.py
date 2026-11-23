"""Candado FIRMA-DELTA: la firma sobrevive a una sincronización si el delta es idéntico.

- Rojo sin el fix: PR firmada sobre A, sincronizada con main en B (mismo delta),
  hoy falla con «faltan aprobaciones»; con el fix pasa y la fila usada dice
  `heredada de <sha12> (patch-id igual)`.
- Seguridad: una línea más en el delta cambia el patch-id y NO hereda.
- Rol: una firma de técnica heredada no cubre la de PO, ni al revés.
- No se escribe ninguna fila nueva en aprobaciones.jsonl.

Test de integración: usa un repo git real en un tempdir (decorador @integracion).
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tests  # noqa: E402,F401 — activa el guard de protocolo y el aislamiento
from integracion import integracion  # noqa: E402
from dw import aprobaciones  # noqa: E402

CANDADO_GLOBAL = True
PR = 7
HEREDADA = "heredada de {} (patch-id igual)"


def git(repo: Path, *args: str) -> str:
    resultado = subprocess.run(["git", "-C", str(repo), *args],
                               capture_output=True, text=True)
    if resultado.returncode:
        raise AssertionError(f"git {' '.join(args)}: {resultado.stderr.strip()}")
    return resultado.stdout.strip()


@integracion
class FirmaDeltaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.project = self.base / "app"
        self.project.mkdir()
        self.gestion = self.base / "gestion"
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n',
            encoding="utf-8",
        )
        self._repo()

    def _repo(self):
        p = self.project
        git(p, "init", "-q", "-b", "main")
        git(p, "config", "user.email", "dev@example.test")
        git(p, "config", "user.name", "Dev")
        (p / "base.txt").write_text("base\n", encoding="utf-8")
        git(p, "add", ".")
        git(p, "commit", "-q", "-m", "base")
        git(p, "update-ref", "refs/remotes/origin/main", "HEAD")

        git(p, "checkout", "-q", "-b", "feature")
        (p / "delta.txt").write_text("linea 1\nlinea 2\n", encoding="utf-8")
        git(p, "add", ".")
        git(p, "commit", "-q", "-m", "delta")
        self.sha_a = git(p, "rev-parse", "HEAD")

        # main avanza; la PR se sincroniza con rebase: el delta contra el
        # merge-base queda línea a línea idéntico, pero el head cambia.
        git(p, "checkout", "-q", "main")
        (p / "main.txt").write_text("avance de main\n", encoding="utf-8")
        git(p, "add", ".")
        git(p, "commit", "-q", "-m", "avance main")
        git(p, "update-ref", "refs/remotes/origin/main", "HEAD")
        git(p, "checkout", "-q", "feature")
        git(p, "rebase", "-q", "main")
        self.sha_b = git(p, "rev-parse", "HEAD")
        self.assertNotEqual(self.sha_a, self.sha_b)
        # El fixture es válido: el patch-id calculado por el test es el mismo.
        self.assertEqual(self.patch_id(self.sha_a), self.patch_id(self.sha_b))

    def patch_id(self, sha: str) -> str:
        """Cálculo independiente (del test) del diseño del ticket."""
        base = git(self.project, "merge-base", "origin/main", sha)
        diff = git(self.project, "diff", base, sha)
        r = subprocess.run(["git", "patch-id", "--stable"], input=diff,
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.split()[0]

    def firmar(self, sha: str, *roles: str) -> Path:
        path = self.gestion / ".sesiones/aprobaciones.jsonl"
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("a", encoding="utf-8") as f:
            for rol in roles:
                f.write(json.dumps({"pr": PR, "sha": sha, "por": rol}) + "\n")
        return path

    def test_rojo_sin_fix_firma_sobre_A_autoriza_B_mismo_delta(self):
        self.firmar(self.sha_a, "po", "tecnica")
        filas = aprobaciones.exigir(str(self.project), "inbox", PR, self.sha_b) or []
        self.assertEqual({f["por"] for f in filas}, {"po", "tecnica"})
        for fila in filas:
            self.assertEqual(fila["sha"], self.sha_a)
            self.assertIn(HEREDADA.format(self.sha_a[:12]), fila.get("heredada", ""))

    def test_seguridad_una_linea_nueva_en_el_delta_no_hereda(self):
        (self.project / "delta.txt").write_text(
            "linea 1\nlinea 2\nlinea 3\n", encoding="utf-8")
        git(self.project, "add", ".")
        git(self.project, "commit", "-q", "-m", "una línea más")
        sha_c = git(self.project, "rev-parse", "HEAD")
        self.assertNotEqual(self.patch_id(self.sha_a), self.patch_id(sha_c))
        self.firmar(self.sha_a, "po", "tecnica")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones"):
            aprobaciones.exigir(str(self.project), "inbox", PR, sha_c)

    def test_rol_tecnica_heredada_no_cubre_po(self):
        self.firmar(self.sha_a, "tecnica")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones po") as ctx:
            aprobaciones.exigir(str(self.project), "inbox", PR, self.sha_b)
        self.assertNotIn("tecnica", str(ctx.exception))

    def test_mensaje_de_exigir_dice_sha_de_origen(self):
        self.firmar(self.sha_a, "po")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones tecnica") as ctx:
            aprobaciones.exigir(str(self.project), "inbox", PR, self.sha_b)
        self.assertIn(HEREDADA.format(self.sha_a[:12]), str(ctx.exception))

    def test_no_escribe_filas_nuevas_en_aprobaciones_jsonl(self):
        path = self.firmar(self.sha_a, "po", "tecnica")
        antes = path.read_text(encoding="utf-8")
        aprobaciones.exigir(str(self.project), "inbox", PR, self.sha_b)
        self.assertEqual(path.read_text(encoding="utf-8"), antes)

    def test_firma_exacta_sigue_valiendo(self):
        self.firmar(self.sha_b, "po", "tecnica")
        filas = aprobaciones.exigir(str(self.project), "inbox", PR, self.sha_b) or []
        self.assertEqual({f["por"] for f in filas}, {"po", "tecnica"})
        self.assertTrue(all(not f.get("heredada") for f in filas))


if __name__ == "__main__":
    unittest.main()
