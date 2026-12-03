#!/usr/bin/env python3
"""SKILL-BIN-SUCIO (M-6311): el binario publicado no ensucia la skill y un
`pull` manual termina con el binario del nuevo HEAD.

Dobles de git y de cargo: sin red ni compilación real. Cada test es semilla del
ticket Rust equivalente (regla de migración M-2792).
"""
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import sweep.skill_sync as skill_al_dia  # noqa: E402

RAIZ = Path(__file__).resolve().parents[4]
IGNORE = RAIZ / ".gitignore"

VIEJO = "1" * 40
NUEVO = "2" * 40
MARCA = ".git/relay-bin-head"  # literal: el test también corre sobre la base sin el fix


class GitFalso:
    """Doble de `git -C <skill>`: foto, merge fast-forward y reversión."""

    def __init__(self, status="", head=VIEJO, remoto=NUEVO):
        self.status = status
        self.head = head
        self.remoto = remoto
        self.llamadas = []

    def __call__(self, skill, *args):
        self.llamadas.append(tuple(args))
        if args == ("rev-parse", "--git-dir"):
            return ".git"
        if args == ("rev-parse", skill_al_dia.REMOTO):
            return self.remoto
        if args == ("rev-parse", "HEAD"):
            return self.head
        if args == ("rev-parse", "--abbrev-ref", "HEAD"):
            return "main"
        if args == ("status", "--porcelain"):
            return self.status
        if args[:2] == ("rev-list", "--count"):
            return "1" if args[2] == "%s..%s" % (VIEJO, NUEVO) else "0"
        if args[:2] == ("merge", "--ff-only"):
            self.head = self.remoto
            return "Fast-forward"
        if args[:2] == ("reset", "--hard"):
            self.head = args[2]
            return ""
        raise AssertionError("git inesperado: %r" % (args,))


class SkillBinSucioTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.skill = Path(self.tmp.name) / "skill"
        self.skill.mkdir()
        (self.skill / ".git").mkdir()  # git-dir del doble: la marca no ensucia status

    def _verificar(self, git, compilar=None, enviar=None):
        """`verificar` real, sin red, cargo ni procesos sueltos."""
        if compilar is None:
            compilar = lambda skill: None
        if enviar is None:
            enviar = lambda *a: None
        with patch.object(skill_al_dia, "_es_binario", return_value=False), \
             patch.object(skill_al_dia, "_compilar", side_effect=compilar):
            return skill_al_dia.verificar(
                git=git, skill=str(self.skill), enviar=enviar,
                buzones=lambda raiz: [], raiz_buzon=self.tmp.name,
                en_binario=False, reconciliar=lambda argv: None,
                candado_tenido=True)

    def test_bin_ignoreado_estado_limpio_y_verificar_avanza(self):
        # SKILL-BIN-SUCIO-1: semilla del ticket Rust 1.
        sucio = skill_al_dia.estado(GitFalso("?? bin/"), str(self.skill))
        limpio = skill_al_dia.estado(GitFalso(""), str(self.skill))
        self.assertFalse(sucio["limpio"], "bin/relay sin ignorar ensucia la skill")
        self.assertTrue(limpio["limpio"])

        reglas = [r.strip() for r in IGNORE.read_text(encoding="utf-8").splitlines()]
        # El status que vería la skill instalada sale de la regla del repo.
        git = GitFalso("" if "/bin/" in reglas else "?? bin/")
        rechazo = self._verificar(git)
        self.assertIsNone(rechazo, "verificar rechazó aunque bin/relay está publicado")
        self.assertTrue(any(llamada[:2] == ("merge", "--ff-only")
                            for llamada in git.llamadas),
                        "verificar no hizo el merge fast-forward")
        self.assertIn("/bin/", reglas,
                      "`.gitignore` debe ignorar /bin/: si no, estado ve la skill sucia")

    def test_pull_manual_recompila_binario_del_nuevo_head(self):
        # SKILL-BIN-SUCIO-2: semilla del ticket Rust 2.
        # HEAD ya movido con `pull --ff-only`: atras=0, sin pasar por `avanzar`.
        git = GitFalso(head=NUEVO, remoto=NUEVO)
        (self.skill / "bin").mkdir()
        (self.skill / MARCA).write_text(VIEJO, encoding="utf-8")

        def compilar(skill):
            fuente = self.skill / "target" / "release" / "relay"
            fuente.parent.mkdir(parents=True, exist_ok=True)
            fuente.write_bytes(NUEVO.encode())
            return fuente

        rechazo = self._verificar(git, compilar)
        self.assertIsNone(rechazo)
        publicado = self.skill / "bin" / "relay"
        self.assertTrue(publicado.is_file(), "el pull manual dejó el binario sin recompilar")
        self.assertEqual(publicado.read_bytes(), NUEVO.encode())
        self.assertEqual((self.skill / MARCA).read_text(encoding="utf-8"), NUEVO)
        self.assertNotIn(("merge", "--ff-only"), git.llamadas)

    def test_avanzar_marca_y_evita_recompilar_dos_veces(self):
        # SKILL-BIN-SUCIO-3: semilla del ticket Rust 3.
        class Contador:
            llamadas = 0

            def __call__(self, skill):
                self.llamadas += 1
                fuente = self.skill / "target" / "release" / "relay"
                fuente.parent.mkdir(parents=True, exist_ok=True)
                fuente.write_bytes(NUEVO.encode())
                return fuente

        contador = Contador()
        contador.skill = self.skill
        skill_al_dia.avanzar(GitFalso(), str(self.skill), skill_al_dia.REMOTO,
                             compilar=contador)
        marca = self.skill / MARCA
        self.assertTrue(marca.is_file(), "avanzar debe marcar el HEAD del binario")
        self.assertEqual(marca.read_text(encoding="utf-8"), NUEVO)

        otro = Contador()
        otro.skill = self.skill
        self._verificar(GitFalso(head=NUEVO, remoto=NUEVO), otro)
        self.assertEqual(otro.llamadas, 0, "no debe recompilar si la marca ya coincide")

    def test_recompilar_fallida_aviso_al_po_una_vez_por_head(self):
        # SKILL-BIN-SUCIO-4 (R2): semilla del ticket Rust 4.
        git = GitFalso(head=NUEVO, remoto=NUEVO)
        (self.skill / "bin").mkdir()
        (self.skill / MARCA).write_text(VIEJO, encoding="utf-8")
        avisos = []

        def enviar(raiz, to, texto):
            avisos.append((to, texto))

        def compilar(skill):
            raise ValueError("cargo build --release: error[E0425]")

        self.assertIsNone(self._verificar(git, compilar, enviar),
                          "el fallo de recompilación no debe lanzar hacia arriba")
        self.assertEqual(len(avisos), 1, "debe avisar al PO una sola vez")
        self.assertEqual(avisos[0][0], skill_al_dia.roles.po())
        self.assertIn("binario de la skill viejo", avisos[0][1])
        self.assertIn("error[E0425]", avisos[0][1])

        self.assertIsNone(self._verificar(git, compilar, enviar))
        self.assertEqual(len(avisos), 1, "el aviso es una vez por head")


if __name__ == "__main__":
    unittest.main()
