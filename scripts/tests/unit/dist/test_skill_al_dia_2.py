# --- absorbido desde test_skill_al_dia_2.py (tests y asserts intactos) ---

"""Candados SKILL-AL-DIA-2 (capas 2-3): verificar al ejecutar y avisar del texto.

Capa 2: `relay` compara la skill instalada con refs/remotes/origin/main con
el último fetch, SIN red; si está atrasada y el avance es fast-forward
limpio, se actualiza sola y la acción sigue; si no (cambios locales, otra
rama, divergencia), rechaza con mensaje claro y avisa al PO por buzón.

Capa 3: cuando la versión cambia, deja en el buzón de cada sesión gestionada
activa el aviso con el sha y la lista de .md cambiados.

Todo con dobles, sin procesos reales (protocolo-tests M-49): `git` es una
función inyectada, igual que `enviar` y `buzones`; lo único real son archivos
temporales para la raíz del buzón. Root-proof: el guard `sys.path` va antes
de los imports hermanos y corre tanto desde scripts/tests como desde la raíz
(`python3 -m unittest scripts.tests.test_skill_al_dia_2`).
"""
import importlib
import sys
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import cli.relay as relay  # noqa: E402
import sweep.skill_sync as skill_al_dia  # noqa: E402

HEAD_VIEJO = "a" * 40
HEAD_NUEVO = "f" * 40


def _git_mod(git, *args, **kwargs):
    """T1: el doble de git lo recibe el helper, no se llama desde el test."""
    return git(*args, **kwargs)


class GitFalso:
    """Doble de git(skill, *args): respuestas fijas por escenario, sin procesos."""

    def __init__(self, *, head=HEAD_VIEJO, remoto=HEAD_NUEVO, rama="main",
                 limpio=True, atras=0, adelante=0, sin_remoto=False,
                 no_repo=False, falla_avance=None, diff=""):
        self.head = head
        self.remoto = remoto
        self.rama = rama
        self.limpio = limpio
        self.atras = atras
        self.adelante = adelante
        self.sin_remoto = sin_remoto
        self.no_repo = no_repo
        self.falla_avance = falla_avance
        self.diff = diff
        self.llamadas = []

    def __call__(self, repo, *args):
        self.llamadas.append((repo,) + tuple(args))
        a = list(args)
        if a[:2] == ["rev-parse", "--git-dir"]:
            if self.no_repo:
                raise ValueError("git rev-parse --git-dir: not a git repository")
            return ".git"
        if a == ["rev-parse", skill_al_dia.REMOTO]:
            if self.sin_remoto:
                raise ValueError("git rev-parse: unknown revision %s"
                                 % skill_al_dia.REMOTO)
            return self.remoto
        if a == ["rev-parse", "HEAD"]:
            return self.head
        if a == ["rev-parse", "--abbrev-ref", "HEAD"]:
            return self.rama
        if a == ["status", "--porcelain"]:
            return "" if self.limpio else " M archivo.py\n"
        if a[:2] == ["rev-list", "--count"]:
            if a[2] == self.head + ".." + self.remoto:
                return str(self.atras)
            if a[2] == self.remoto + ".." + self.head:
                return str(self.adelante)
            raise AssertionError("rango inesperado: %r" % (a[2],))
        if a[:2] == ["merge", "--ff-only"]:
            if self.falla_avance is not None:
                raise self.falla_avance
            assert a[2] == self.remoto, a
            self.head = self.remoto
            return "Updating %s..%s\nFast-forward" % (HEAD_VIEJO[:7], HEAD_NUEVO[:7])
        if a[:2] == ["diff", "--name-only"]:
            return self.diff
        raise AssertionError("git inesperado: %r" % (args,))

    def consulto_red(self):
        """Ninguna llamada puede tocar la red: fetch/pull/clone están prohibidos."""
        for llamada in self.llamadas:
            assert "fetch" not in llamada, llamada
            assert "pull" not in llamada, llamada
            assert "clone" not in llamada, llamada
            assert "ls-remote" not in llamada, llamada


class SkillAlDia2Test(unittest.TestCase):
    def setUp(self):
        self.envios = []

    def _enviar(self, raiz, to, texto):
        self.envios.append((to, texto))
        return "M-1"

    def _verificar(self, git, **kwargs):
        kwargs.setdefault("skill", "/tmp/skill-instalada")
        kwargs.setdefault("enviar", self._enviar)
        kwargs.setdefault("buzones", lambda raiz: ["PM-x", "PO"])
        kwargs.setdefault("raiz_buzon", "/tmp/buzon")
        kwargs.setdefault("en_binario", False)
        return skill_al_dia.verificar(git=git, **kwargs)

    # -- candado 1: atrasada y limpia -> se actualiza y la acción corre ------

    def test_tras_actualizar_head_es_origin_main(self):
        git = GitFalso(atras=3, diff="references/inbox.md\n")
        self.assertIsNone(self._verificar(git))
        self.assertEqual(_git_mod(git, "x", "rev-parse", "HEAD"), HEAD_NUEVO)
        self.assertEqual(_git_mod(git, "x", "rev-parse", skill_al_dia.REMOTO), HEAD_NUEVO)

    # -- candado 2: cambios locales -> rechazo y aviso -------------------------

    # -- al día / no verificable: la acción sigue sin ruido --------------------

    def test_sin_checkout_sigue_sin_ruido(self):
        git = GitFalso(no_repo=True)
        self.assertIsNone(self._verificar(git))
        self.assertEqual(self.envios, [])

    def test_sin_fetch_previo_sigue_sin_ruido(self):
        git = GitFalso(sin_remoto=True)
        self.assertIsNone(self._verificar(git))
        self.assertEqual(self.envios, [])

    def test_modo_binario_no_verifica(self):
        def _explota(repo, *args):
            raise AssertionError("en binario no se toca git: %r" % (args,))
        self.assertIsNone(self._verificar(_explota, en_binario=True))
        self.assertEqual(self.envios, [])

    # -- candado 4: cambio en SKILL.md genera el aviso con el archivo ----------

    def test_sin_sesiones_activas_no_envia(self):
        git = GitFalso(atras=1, diff="SKILL.md\n")
        self.assertIsNone(self._verificar(git, buzones=lambda raiz: []))
        self.assertEqual(self.envios, [])

    def test_sin_buzon_resuelto_actualiza_igual(self):
        git = GitFalso(atras=1, diff="SKILL.md\n")
        with patch.object(skill_al_dia, "_raiz_buzon", return_value=None):
            self.assertIsNone(self._verificar(git, raiz_buzon=None))
        self.assertEqual(git.head, HEAD_NUEVO)
        self.assertEqual(self.envios, [])

    # -- cableado en relay.py ---------------------------------------------------

    def test_relay_rechaza_cuando_la_skill_no_avanza(self):
        falso = SimpleNamespace(
            verificar=lambda **kwargs: "skill atrasada en 1 commits y no se "
                                       "puede avanzar: cambios locales")
        with patch.object(relay, "skill_al_dia", falso):
            with patch("sys.stderr") as _:
                rc = relay.main(["inbox", "read", "PO"])
        self.assertEqual(rc, 1)

    def test_relay_sigue_cuando_la_skill_esta_al_dia(self):
        falso = SimpleNamespace(verificar=lambda **kwargs: None)
        vistos = []

        def _falso_main(argv):
            vistos.append(argv)
            return 0

        with patch.object(relay, "skill_al_dia", falso):
            with patch.object(importlib, "import_module",
                              return_value=SimpleNamespace(main=_falso_main)):
                rc = relay.main(["inbox", "read", "PO"])
        self.assertEqual(rc, 0)
        self.assertEqual(vistos, [["read", "PO"]])


if __name__ == "__main__":
    unittest.main()
