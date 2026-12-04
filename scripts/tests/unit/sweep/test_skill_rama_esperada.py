"""SKILL-RAMA-ESPERADA (M-2934, bug 2): `verificar()` compara la skill en su
rama esperada (`main`/`origin/main`), no la rama del worktree invocador.

T2 del ticket AVISOS-FALSOS-REGISTRO-Y-SKILL. Rojo sin el fix (`estado()`
medía `HEAD`/`--abbrev-ref` del dir que le pasan y `_skill_dir()` venía de
`SCRUM_SKILL`: invocando desde un worktree en rama `dev/…` decía «atrasada
en N commits» con la skill en `origin/main`): verde con él (si la punta de
`main` local es `origin/main`, devuelve None sin tocar el checkout ajeno).
"""
import tempfile
import unittest
from unittest.mock import patch

import sweep.skill_sync as skill_al_dia  # noqa: E402
from core import main as refmain  # noqa: E402 -- LOCAL es la rama esperada

MAIN = "8" * 40  # origin/main vigente (8f724d21… en el reporte)
DEV = "d" * 40  # punta del worktree en rama dev/…
VIEJO = "e" * 40  # main local genuinamente atrasado


class GitWorktree:
    """Doble de git(skill, *args): el checkout está en rama dev/…"""

    def __init__(self, *, head=DEV, remoto=MAIN, rama="dev/AVISOS-x",
                 esperado=MAIN, atras=3, adelante=0, limpio=True):
        self.head = head
        self.remoto = remoto
        self.rama = rama
        self.esperado = esperado
        self.atras = atras
        self.adelante = adelante
        self.limpio = limpio
        self.llamadas = []

    def __call__(self, skill, *args):
        self.llamadas.append((skill,) + tuple(args))
        a = list(args)
        if a == ["rev-parse", "--git-dir"]:
            return ".git"
        if a == ["rev-parse", skill_al_dia.REMOTO]:
            return self.remoto
        if a == ["rev-parse", "HEAD"]:
            return self.head
        if a == ["rev-parse", "--abbrev-ref", "HEAD"]:
            return self.rama
        if a == ["rev-parse", refmain.LOCAL]:
            if self.esperado is None:
                raise ValueError("git rev-parse: unknown revision refs/heads/main")
            return self.esperado
        if a == ["status", "--porcelain"]:
            return "" if self.limpio else " M archivo.py\n"
        if a[:2] == ["rev-list", "--count"]:
            if a[2] == self.head + ".." + self.remoto:
                return str(self.atras)
            if a[2] == self.remoto + ".." + self.head:
                return str(self.adelante)
            raise AssertionError("rango inesperado: %r" % (a[2],))
        raise AssertionError("git inesperado: %r" % (args,))


class SkillRamaEsperadaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.envios = []

    def _enviar(self, raiz, to, texto):
        self.envios.append((to, texto))
        return "M-1"

    def _verificar(self, git):
        return skill_al_dia.verificar(
            git=git, skill=self.tmp.name, enviar=self._enviar,
            buzones=lambda raiz: [], raiz_buzon=self.tmp.name,
            en_binario=False, reconciliar=lambda argv: None,
            candado_tenido=True)

    def test_skill_en_origin_main_desde_worktree_dev_esta_al_dia(self):
        git = GitWorktree()
        self.assertIsNone(self._verificar(git))
        self.assertEqual(self.envios, [])

    def test_main_local_atrasado_en_otra_rama_sigue_rechazando(self):
        git = GitWorktree(esperado=VIEJO)
        mensaje = self._verificar(git)
        self.assertEqual(mensaje, "[bloqueo] skill atrasada en 3 commits y no "
                                  "se puede avanzar: otra rama dev/AVISOS-x")
        # El aviso va al PO de la gestión vigente (sin fijar el buzón: el
        # valor ambiente cambia entre el checkout de dev y el canónico).
        self.assertEqual([to for to, _ in self.envios],
                         [skill_al_dia.roles.po()])

    def test_sin_main_local_mantiene_el_comportamiento_viejo(self):
        git = GitWorktree(esperado=None)
        mensaje = self._verificar(git)
        self.assertIn("otra rama dev/AVISOS-x", mensaje)


if __name__ == "__main__":
    unittest.main()
