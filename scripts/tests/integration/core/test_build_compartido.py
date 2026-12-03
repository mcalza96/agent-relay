"""BUILD-COMPARTIDO: una caché de compilación por repositorio y sin copias del repo.

Rojo sin el fix: `core.build_cache` no existía, el gate no pasaba
CARGO_TARGET_DIR a su temporal (cada suite recompilaba todas las dependencias)
y el guard dejaba a un agente clonar el repo en un tmp.
Ejecutar: `cd scripts && python3 -m unittest tests.integration.core.test_build_compartido`.
"""
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from core import build_cache
from tests.integracion import integracion

SCRIPTS = Path(__file__).resolve().parents[3]
REPO = SCRIPTS.parent


def _git(*args, cwd):
    subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True)


@integracion
class DirTargetTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.repo = self.tmp / "mi-repo"
        self.repo.mkdir()
        _git("init", "-q", "-b", "main", cwd=self.repo)
        _git("-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q",
             "--allow-empty", "-m", "c", cwd=self.repo)
        self.wt = self.tmp / "otra-carpeta" / "wt"
        _git("worktree", "add", "-q", "--detach", str(self.wt), cwd=self.repo)

    def test_repo_y_worktree_comparten_el_mismo_target(self):
        self.assertEqual(build_cache.dir_target(self.repo), build_cache.dir_target(self.wt))
        self.assertEqual(build_cache.dir_target(self.wt).parent.name, "mi-repo")

    def test_el_valor_del_usuario_gana(self):
        with mock.patch.dict(os.environ, {"CARGO_TARGET_DIR": "/propio"}):
            self.assertEqual(build_cache.entorno(self.wt), {"CARGO_TARGET_DIR": "/propio"})
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("CARGO_TARGET_DIR", None)
            self.assertEqual(build_cache.entorno(self.wt)["CARGO_TARGET_DIR"],
                             str(build_cache.dir_target(self.repo)))

    def test_gate_no_da_cache_a_arbol_anterior(self):
        # BUILD-LEGADO: sin build_cache.py el árbol trae el binario_relay viejo.
        self.assertEqual(build_cache.entorno_para_arbol(self.repo, self.wt), {})
        (self.wt / "scripts/core").mkdir(parents=True)
        (self.wt / "scripts/core/build_cache.py").write_text("")
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("CARGO_TARGET_DIR", None)
            self.assertIn("CARGO_TARGET_DIR", build_cache.entorno_para_arbol(self.repo, self.wt))

    def test_fijar_escribe_config_solo_en_arbol_rust_y_sin_pisar(self):
        self.assertIsNone(build_cache.fijar_en_worktree(self.wt))  # sin Cargo.toml
        (self.wt / "Cargo.toml").write_text("[workspace]\n")
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("CARGO_TARGET_DIR", None)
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


@integracion
class GuardCopiaRepoTest(unittest.TestCase):
    CASOS = {
        "git clone /Users/x/agent-relay /tmp/b": True,
        "cd /tmp && git -C /Users/x/repo worktree add /tmp/y HEAD": True,
        "GIT_DIR=x /usr/bin/git clone a b": True,
        "git worktree list": False,
        "git show main:a.py": False,
        'echo "git clone"': False,
        'relay inbox send x "git clone y"': False,
    }

    def test_copia_del_repo_se_bloquea_y_lo_demas_pasa(self):
        modulo = (REPO / "adapters/lib/reglas_shell.js").as_uri()
        script = (f"import({json.dumps(modulo)}).then(r => console.log(JSON.stringify("
                  f"{json.dumps(list(self.CASOS))}.map(c => r.isCopiaRepoBlocked(c)))))")
        salida = subprocess.run(["node", "-e", script], capture_output=True, text=True,
                                check=True, timeout=60).stdout
        self.assertEqual(dict(zip(self.CASOS, json.loads(salida))), self.CASOS)


if __name__ == "__main__":
    unittest.main()
