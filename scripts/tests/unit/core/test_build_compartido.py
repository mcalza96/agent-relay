"""BUILD-COMPARTIDO: una caché de compilación por repositorio.

Rojo sin el fix: `core.build_cache` no existía y el gate no pasaba
CARGO_TARGET_DIR a su temporal (cada suite recompilaba todas las dependencias).
Unitario: `git rev-parse` va con un doble (frontera T1/T3); el caso del guard
copia-repo vive en `integration/core/test_guard.py`.
Ejecutar: `cd scripts && python3 -m unittest tests.unit.core.test_build_compartido`.
"""
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from core import build_cache

SCRIPTS = Path(__file__).resolve().parents[3]
REPO = SCRIPTS.parent


def _git_comun(raiz_comun):
    """Doble de `git rev-parse --git-common-dir`: todo árbol apunta a `raiz_comun/.git`."""
    def correr(argv, **_):
        return subprocess.CompletedProcess(argv, 0, stdout=f"{raiz_comun}/.git\n", stderr="")
    return correr


class DirTargetTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.repo = self.tmp / "mi-repo"
        self.wt = self.tmp / "otra-carpeta" / "wt"
        self.wt.mkdir(parents=True)
        parche = mock.patch.object(build_cache.subprocess, "run", _git_comun(self.repo))
        parche.start()
        self.addCleanup(parche.stop)
        entorno = mock.patch.dict(os.environ, {}, clear=False)
        entorno.start()
        self.addCleanup(entorno.stop)
        os.environ.pop("CARGO_TARGET_DIR", None)

    def test_repo_y_worktree_comparten_el_mismo_target(self):
        self.assertEqual(build_cache.dir_target(self.repo), build_cache.dir_target(self.wt))
        self.assertEqual(build_cache.dir_target(self.wt).parent.name, "mi-repo")

    def test_el_valor_del_usuario_gana(self):
        self.assertEqual(build_cache.entorno(self.wt)["CARGO_TARGET_DIR"],
                         str(build_cache.dir_target(self.repo)))
        os.environ["CARGO_TARGET_DIR"] = "/propio"
        self.assertEqual(build_cache.entorno(self.wt), {"CARGO_TARGET_DIR": "/propio"})

    def test_gate_no_da_cache_a_arbol_anterior(self):
        # BUILD-LEGADO: sin build_cache.py el árbol trae el binario_relay viejo.
        self.assertEqual(build_cache.entorno_para_arbol(self.repo, self.wt), {})
        (self.wt / "scripts/core").mkdir(parents=True)
        (self.wt / "scripts/core/build_cache.py").write_text("")
        self.assertIn("CARGO_TARGET_DIR", build_cache.entorno_para_arbol(self.repo, self.wt))

    def test_fijar_escribe_config_solo_en_arbol_rust_y_sin_pisar(self):
        self.assertIsNone(build_cache.fijar_en_worktree(self.wt))  # sin Cargo.toml
        (self.wt / "Cargo.toml").write_text("[workspace]\n")
        config = build_cache.fijar_en_worktree(self.wt)
        self.assertIn(f'target-dir = "{build_cache.dir_target(self.repo)}"',
                      config.read_text())
        config.write_text("# del proyecto\n")
        self.assertIsNone(build_cache.fijar_en_worktree(self.wt))
        self.assertEqual(config.read_text(), "# del proyecto\n")


class PuntosDeUsoTest(unittest.TestCase):
    def test_gate_alta_y_tests_usan_el_mismo_punto(self):
        self.assertIn("build_cache.entorno_para_arbol(project, temporal)",
                      (SCRIPTS / "gate/runner.py").read_text(encoding="utf-8"))
        self.assertIn("build_cache.fijar_en_worktree(directory)",
                      (SCRIPTS / "worktree/delivery.py").read_text(encoding="utf-8"))
        self.assertIn("build_cache.entorno(REPO)",
                      (SCRIPTS / "tests/binario_relay.py").read_text(encoding="utf-8"))

    def test_config_generada_no_se_versiona(self):
        self.assertIn("/.cargo/config.toml",
                      (REPO / ".gitignore").read_text(encoding="utf-8").splitlines())


if __name__ == "__main__":
    unittest.main()
