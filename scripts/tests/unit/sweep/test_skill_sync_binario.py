#!/usr/bin/env python3
"""RUST-22A: `avanzar` publica el binario relay de forma atómica.

Sin cargo real: `compilar` es un doble, `instalar` es el real (solo copia y
rename) y el git recuerda los `reset --hard` de la reversión.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, HERE)
import sweep.skill_sync as skill_al_dia  # noqa: E402
from core import rust_puente  # noqa: E402

VIEJO = "1" * 40
NUEVO = "2" * 40


class GitFalso:
    def __init__(self):
        self.head = VIEJO
        self.llamadas = []

    def __call__(self, skill, *args):
        self.llamadas.append((skill, *args))
        if args == ("rev-parse", "HEAD"):
            return self.head
        if args[:2] == ("merge", "--ff-only"):
            self.head = NUEVO
            return "Fast-forward"
        if args[:2] == ("reset", "--hard"):
            self.head = args[2]
            return ""
        raise AssertionError("git inesperado: %r" % (args,))


class SkillSyncBinarioTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.skill = Path(self.tmp.name) / "skill"
        (self.skill / "target" / "release").mkdir(parents=True)

    def _compila(self, contenido=b"binario-relay"):
        """Doble de cargo: deja el binario donde lo dejaría `cargo build`."""
        fuente = self.skill / "target" / "release" / "relay"

        def compilar(skill):
            fuente.write_bytes(contenido)
            return fuente

        return compilar

    def test_build_ok_instala_binario_ejecutable(self):
        git = GitFalso()
        head = skill_al_dia.avanzar(git, str(self.skill), skill_al_dia.REMOTO,
                                    compilar=self._compila())
        destino = self.skill / "bin" / "relay"
        self.assertEqual(head, NUEVO)
        self.assertEqual(destino.read_bytes(), b"binario-relay")
        self.assertTrue(destino.stat().st_mode & 0o111)
        self.assertFalse((self.skill / "bin" / "relay.tmp").exists())
        self.assertNotIn(("reset", "--hard"), [c[1:] for c in git.llamadas])

    def test_build_roto_conserva_version_anterior(self):
        git = GitFalso()
        (self.skill / "bin").mkdir()
        anterior = self.skill / "bin" / "relay"
        anterior.write_bytes(b"version-anterior")

        def roto(skill):
            raise ValueError("cargo build --release: error[E0001]")

        with self.assertRaisesRegex(ValueError, "cargo build --release"):
            skill_al_dia.avanzar(git, str(self.skill), skill_al_dia.REMOTO,
                                 compilar=roto)
        self.assertEqual(git.head, VIEJO)
        self.assertEqual(anterior.read_bytes(), b"version-anterior")
        self.assertIn(("reset", "--hard", VIEJO), [c[1:] for c in git.llamadas])

    def test_sin_binario_compilado_falla_explicitamente_y_revierte(self):
        git = GitFalso()

        def sin_binario(skill):
            return self.skill / "target" / "release" / "relay"  # no existe

        with self.assertRaisesRegex(ValueError, "sin binario compilado"):
            skill_al_dia.avanzar(git, str(self.skill), skill_al_dia.REMOTO,
                                 compilar=sin_binario)
        self.assertEqual(git.head, VIEJO)
        self.assertFalse((self.skill / "bin" / "relay").exists())


class RustPuenteTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = Path(self.tmp.name) / "repo"
        self.skill = Path(self.tmp.name) / "skill"

    def _contexto(self):
        """Aísla repo y skill del entorno real: sin SCRUM_SKILL y sin target real."""
        return (patch.object(rust_puente, "__file__",
                             str(self.repo / "scripts" / "core" / "rust_puente.py")),
                patch.object(rust_puente.installation, "skill_dir",
                             return_value=self.skill),
                patch.dict(os.environ, {"SCRUM_SKILL": ""}))

    def test_resuelve_binario_de_la_skill_sin_SCRUM_SKILL(self):
        binario = self.skill / "bin" / "relay"
        binario.parent.mkdir(parents=True)
        binario.write_bytes(b"x")
        padre, skill_dir, entorno = self._contexto()
        with padre, skill_dir, entorno:
            self.assertEqual(rust_puente._binario(), binario)

    def test_sin_binario_llamar_falla_con_error_explicito(self):
        padre, skill_dir, entorno = self._contexto()
        with padre, skill_dir, entorno:
            self.assertIsNone(rust_puente._binario())
            with self.assertRaisesRegex(RuntimeError, "sin binario relay"):
                rust_puente.llamar("cualquiera", {})


if __name__ == "__main__":
    unittest.main()
