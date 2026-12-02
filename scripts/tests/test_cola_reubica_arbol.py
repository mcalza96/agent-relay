"""COLA-REUBICA-ARBOL: la firma vale para un head con el mismo árbol fusionado con main.

- Criterio 1 y 5: unitarios con doble de `fila_merge._git`, sin subprocess.
- Criterios 2, 3 y 4: e2e `@integracion` con repo plantilla por clase y copia
  por test, como en `test_firma_delta`. El git real vive en ayudantes de la
  clase, no en los métodos de test (sin deuda T1 nueva en `frontera.txt`).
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
from worktree_fixture import lento  # noqa: E402
from worktree import approvals as aprobaciones; from gate import merge_row as fila_merge  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True
PR = 7
HEREDADA = "heredada de {} (mismo árbol fusionado)"

SHA_A = "a" * 40
SHA_B = "b" * 40
MAL_SH = "no-es-un-sha"
MAIN = "d" * 40
ARBOL = "e" * 40
OTRO_ARBOL = "f" * 40

CODIGO_BASE = "def uno():\n    return 1\n\ndef dos():\n    return 10\n"
CODIGO_PR = "def uno():\n    return 1\n\ndef dos():\n    return 20\n"
CODIGO_MAIN_VECINO = "def uno():\n    return 11\n\ndef dos():\n    return 10\n"
CODIGO_INDENTADO = "def uno():\n    return 1\n\ndef dos():\n  return 20\n"
CODIGO_MAIN_CONFLICTO = "def uno():\n    return 1\n\ndef dos():\n    return 30\n"
CODIGO_RESUELTO = "def uno():\n    return 1\n\ndef dos():\n    return 25\n"


def git_repo(repo: Path, *args: str) -> str:
    resultado = subprocess.run(["git", "-C", str(repo), *args],
                               capture_output=True, text=True)
    if resultado.returncode:
        raise AssertionError(f"git {' '.join(args)}: {resultado.stderr.strip()}")
    return resultado.stdout.strip()


class MismaFusionUnit(unittest.TestCase):
    """Criterio 1: el doble de `_git` sustituye a git (sin subprocess)."""

    @staticmethod
    def _proc(code: int, salida: str = "", error: str = "") -> subprocess.CompletedProcess:
        return subprocess.CompletedProcess([], code, salida, error)

    def test_iguales_true_sin_llamar_a_git(self):
        with mock.patch.object(fila_merge, "_git",
                               side_effect=AssertionError("git no debía llamarse")) as doble:
            self.assertTrue(fila_merge.misma_fusion("proyecto", SHA_A, SHA_A))
        doble.assert_not_called()

    def test_mismo_arbol_y_codigo_cero_true(self):
        respuestas = [self._proc(0, MAIN + "\n"),
                      self._proc(0, ARBOL + "\n"),
                      self._proc(0, ARBOL + "\n")]
        with mock.patch.object(fila_merge, "_git", side_effect=respuestas) as doble:
            self.assertTrue(fila_merge.misma_fusion("proyecto", SHA_A, SHA_B))
        self.assertEqual(doble.call_count, 3)

    def test_arboles_distintos_false(self):
        respuestas = [self._proc(0, MAIN + "\n"),
                      self._proc(0, ARBOL + "\n"),
                      self._proc(0, OTRO_ARBOL + "\n")]
        with mock.patch.object(fila_merge, "_git", side_effect=respuestas):
            self.assertFalse(fila_merge.misma_fusion("proyecto", SHA_A, SHA_B))

    def test_merge_tree_conflicto_code_1_false(self):
        respuestas = [self._proc(0, MAIN + "\n"),
                      self._proc(0, ARBOL + "\n"),
                      self._proc(1, "", "conflictos de texto")]
        with mock.patch.object(fila_merge, "_git", side_effect=respuestas):
            self.assertFalse(fila_merge.misma_fusion("proyecto", SHA_A, SHA_B))

    def test_git_que_falla_false(self):
        with mock.patch.object(fila_merge, "_git", side_effect=OSError("git roto")):
            self.assertFalse(fila_merge.misma_fusion("proyecto", SHA_A, SHA_B))

    def test_sha_invalido_false(self):
        respuestas = [self._proc(0, MAIN + "\n"),
                      self._proc(128, "", "bad revision"),
                      self._proc(128, "", "bad revision")]
        with mock.patch.object(fila_merge, "_git", side_effect=respuestas):
            self.assertFalse(fila_merge.misma_fusion("proyecto", MAL_SH, SHA_B))

    def test_aprobaciones_ya_no_tiene_patch_id(self):
        self.assertFalse(hasattr(aprobaciones, "_patch_id"))


@integracion
class ColaReubicaArbolE2e(unittest.TestCase):
    """Criterios 2, 3 y 4: cableado real con git sobre repo plantilla."""

    @classmethod
    def setUpClass(cls):
        cls.plantilla = Path(tempfile.mkdtemp(prefix="cola-arbol-plantilla-"))
        cls.sha_a = cls._repo(cls.plantilla)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(str(cls.plantilla), ignore_errors=True)

    @classmethod
    def _repo(cls, base: Path) -> str:
        project = base / "app"
        project.mkdir()
        git_repo(project, "init", "-q", "-b", "main")
        git_repo(project, "config", "user.email", "dev@example.test")
        git_repo(project, "config", "user.name", "Dev")
        (project / "codigo.py").write_text(CODIGO_BASE, encoding="utf-8")
        (project / "vecino.txt").write_text("vecino\n", encoding="utf-8")
        git_repo(project, "add", ".")
        git_repo(project, "commit", "-q", "-m", "base")
        git_repo(project, "update-ref", "refs/remotes/origin/main", "HEAD")
        git_repo(project, "checkout", "-q", "-b", "feature")
        (project / "codigo.py").write_text(CODIGO_PR, encoding="utf-8")
        git_repo(project, "add", "codigo.py")
        git_repo(project, "commit", "-q", "-m", "cambio de la PR")
        return git_repo(project, "rev-parse", "HEAD")

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        shutil.copytree(str(self.plantilla / "app"), str(self.project), symlinks=True)
        self.gestion = base / "gestion"
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po"]\n', encoding="utf-8")
        self.raiz = base / "root"
        self.raiz.mkdir()

    def _firmar(self, sha: str):
        ruta = self.gestion / ".sesiones/aprobaciones.jsonl"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        with ruta.open("a", encoding="utf-8") as archivo:
            archivo.write(json.dumps({"pr": PR, "sha": sha, "por": "po"}) + "\n")

    def _cabeza(self, ref: str = "HEAD") -> str:
        return git_repo(self.project, "rev-parse", ref)

    def _commitear(self, mensaje: str) -> str:
        git_repo(self.project, "add", "codigo.py")
        git_repo(self.project, "commit", "-q", "-m", mensaje)
        return self._cabeza()

    def _avanza_main(self, codigo: str, mensaje: str):
        git_repo(self.project, "checkout", "-q", "main")
        (self.project / "codigo.py").write_text(codigo, encoding="utf-8")
        self._commitear(mensaje)
        git_repo(self.project, "update-ref", "refs/remotes/origin/main", "HEAD")
        git_repo(self.project, "checkout", "-q", "feature")

    @lento("repo plantilla con git real: rebase y merge-tree")
    def test_criterio2_hereda_tras_reubicar_limpio_con_contexto_vecino(self):
        # main toca una línea vecina del mismo archivo: el contexto del diff
        # cambia (patch-id distinto) pero el árbol fusionado es el mismo.
        self._avanza_main(CODIGO_MAIN_VECINO, "avance main vecino")
        git_repo(self.project, "rebase", "-q", "main")
        b = self._cabeza()
        self.assertNotEqual(b, self.sha_a)
        self.assertTrue(fila_merge.misma_fusion(str(self.project), self.sha_a, b))
        self._firmar(self.sha_a)
        filas = aprobaciones.exigir(str(self.project), str(self.raiz), PR, b) or []
        self.assertEqual({f["por"] for f in filas}, {"po"})
        self.assertEqual(filas[0]["sha"], self.sha_a)
        self.assertIn(HEREDADA.format(self.sha_a[:12]), filas[0].get("heredada", ""))

    @lento("repo plantilla con git real: dos merge-tree sobre la indentación")
    def test_criterio3_rechaza_indentacion_que_patch_id_dejaba_pasar(self):
        # B = A más un cambio de indentación: el patch-id es el mismo (ignora
        # espacios), pero el árbol fusionado no. En Python la indentación es código.
        (self.project / "codigo.py").write_text(CODIGO_INDENTADO, encoding="utf-8")
        b = self._commitear("cambio de indentación")
        self.assertFalse(fila_merge.misma_fusion(str(self.project), self.sha_a, b))
        self._firmar(self.sha_a)
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones"):
            aprobaciones.exigir(str(self.project), str(self.raiz), PR, b)

    @lento("repo plantilla con git real: conflicto y resolución")
    def test_criterio4_conflicto_resuelto_no_hereda(self):
        self._avanza_main(CODIGO_MAIN_CONFLICTO, "avance main en la misma línea")
        main = self._cabeza("origin/main")
        self.assertFalse(fila_merge.misma_fusion(str(self.project), self.sha_a, main))
        (self.project / "codigo.py").write_text(CODIGO_RESUELTO, encoding="utf-8")
        b = self._commitear("conflicto resuelto")
        self._firmar(self.sha_a)
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones"):
            aprobaciones.exigir(str(self.project), str(self.raiz), PR, b)


if __name__ == "__main__":
    unittest.main()
