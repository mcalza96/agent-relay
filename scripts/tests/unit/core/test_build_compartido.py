"""BUILD-POR-ARBOL (antes BUILD-COMPARTIDO): cada árbol compila en su propio target.

Rojo sin el fix: `core.build_cache` no existía y el gate no pasaba
CARGO_TARGET_DIR a su temporal (cada suite recompilaba todas las dependencias).
Unitario (sin git ni cargo); el caso del guard
copia-repo vive en `integration/core/test_guard.py`.
Ejecutar: `cd scripts && python3 -m unittest tests.unit.core.test_build_compartido`.
"""
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from core import build_cache

SCRIPTS = Path(__file__).resolve().parents[3]
REPO = SCRIPTS.parent


class DirTargetTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.repo = self.tmp / "mi-repo"
        self.wt = self.tmp / "otra-carpeta" / "wt"
        self.wt.mkdir(parents=True)
        entorno = mock.patch.dict(os.environ, {}, clear=False)
        entorno.start()
        self.addCleanup(entorno.stop)
        os.environ.pop("CARGO_TARGET_DIR", None)

    def test_cada_arbol_compila_en_su_propio_target(self):
        # BUILD-POR-ARBOL: un target compartido hacía que cargo diera por fresco
        # el crate del workspace compilado por OTRO árbol (mismo hash, dep-info
        # con rutas del otro árbol) y el gate probaba código ajeno (#1050).
        self.assertNotEqual(build_cache.dir_target(self.repo), build_cache.dir_target(self.wt))
        self.assertEqual(build_cache.dir_target(self.wt), self.wt.resolve() / "target")
        self.assertEqual(build_cache.entorno_para_arbol(self.repo, self._con_modulo(self.wt)),
                         {"CARGO_TARGET_DIR": str(self.wt.resolve() / "target")})

    def _con_modulo(self, arbol):
        (arbol / "scripts/core").mkdir(parents=True, exist_ok=True)
        (arbol / "scripts/core/build_cache.py").write_text("")
        return arbol

    def test_el_valor_del_usuario_gana(self):
        self.assertEqual(build_cache.entorno(self.wt)["CARGO_TARGET_DIR"],
                         str(build_cache.dir_target(self.wt)))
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
        self.assertIn(f'target-dir = "{build_cache.dir_target(self.wt)}"',
                      config.read_text())
        config.write_text("# del proyecto\n")
        self.assertIsNone(build_cache.fijar_en_worktree(self.wt))
        self.assertEqual(config.read_text(), "# del proyecto\n")


class PuntosDeUsoTest(unittest.TestCase):
    def test_gate_alta_y_tests_usan_el_mismo_punto(self):
        arbol = (SCRIPTS.parent / "crates/relay-gate/src/tree.rs").read_text(encoding="utf-8")
        self.assertIn('"CARGO_TARGET_DIR"', arbol)
        self.assertIn('tree.join("target")', arbol)
        self.assertIn("build_cache.fijar_en_worktree(directory)",
                      (SCRIPTS / "worktree/delivery.py").read_text(encoding="utf-8"))
        self.assertIn("build_cache.entorno(REPO)",
                      (SCRIPTS / "tests/binario_relay.py").read_text(encoding="utf-8"))

    def test_config_generada_no_se_versiona(self):
        self.assertIn("/.cargo/config.toml",
                      (REPO / ".gitignore").read_text(encoding="utf-8").splitlines())


if __name__ == "__main__":
    unittest.main()
