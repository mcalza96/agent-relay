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

    def test_atrasada_y_limpia_se_actualiza_y_la_accion_corre(self):
        git = GitFalso(atras=2, diff="SKILL.md\nreferences/inbox.md\n")
        self.assertIsNone(self._verificar(git))
        self.assertIn(("/tmp/skill-instalada", "merge", "--ff-only", HEAD_NUEVO),
                      git.llamadas)
        self.assertEqual(git.head, HEAD_NUEVO)
        git.consulto_red()

    def test_tras_actualizar_head_es_origin_main(self):
        git = GitFalso(atras=3, diff="references/inbox.md\n")
        self.assertIsNone(self._verificar(git))
        self.assertEqual(_git_mod(git, "x", "rev-parse", "HEAD"), HEAD_NUEVO)
        self.assertEqual(_git_mod(git, "x", "rev-parse", skill_al_dia.REMOTO), HEAD_NUEVO)

    # -- candado 2: cambios locales -> rechazo y aviso -------------------------

    def test_con_cambios_locales_rechaza_y_avisa(self):
        git = GitFalso(atras=1, limpio=False)
        mensaje = self._verificar(git)
        self.assertEqual(mensaje,
                     "[bloqueo] skill atrasada en 1 commits y no se puede avanzar: cambios locales")
        self.assertNotIn(("/tmp/skill-instalada", "merge", "--ff-only", HEAD_NUEVO),
                         git.llamadas)
        self.assertEqual([to for to, _ in self.envios], ["PO"])
        self.assertIn("cambios locales", self.envios[0][1])
        git.consulto_red()

    def test_divergencia_rechaza_y_avisa(self):
        git = GitFalso(atras=2, adelante=1)
        mensaje = self._verificar(git)
        self.assertEqual(mensaje,
                     "[bloqueo] skill atrasada en 2 commits y no se puede avanzar: divergencia")
        self.assertEqual([to for to, _ in self.envios], ["PO"])

    def test_otra_rama_rechaza_y_avisa(self):
        git = GitFalso(atras=1, rama="dev/T-1")
        mensaje = self._verificar(git)
        self.assertEqual(mensaje, "[bloqueo] skill atrasada en 1 commits y no se puede avanzar: "
                                 "otra rama dev/T-1")
        self.assertEqual([to for to, _ in self.envios], ["PO"])

    def test_avance_fallido_rechaza_y_avisa(self):
        git = GitFalso(atras=1, falla_avance=ValueError("git merge --ff-only: fatal"))
        mensaje = self._verificar(git)
        self.assertIn("skill atrasada en 1 commits y no se puede avanzar: "
                      "no se pudo avanzar: ", mensaje)
        self.assertEqual([to for to, _ in self.envios], ["PO"])

    # -- al día / no verificable: la acción sigue sin ruido --------------------

    def test_al_dia_deja_correr_sin_tocar_nada(self):
        git = GitFalso(atras=0)
        self.assertIsNone(self._verificar(git))
        self.assertEqual(self.envios, [])
        for llamada in git.llamadas:
            self.assertNotEqual(list(llamada[1:3]), ["merge", "--ff-only"])
        git.consulto_red()

    def test_adelantada_sin_atraso_deja_correr(self):
        git = GitFalso(atras=0, adelante=2)
        self.assertIsNone(self._verificar(git))
        self.assertEqual(self.envios, [])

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

    def test_cambio_en_skill_md_genera_aviso_con_archivo(self):
        git = GitFalso(atras=1, diff="SKILL.md\nreferences/inbox.md\ndream.py\n")
        self.assertIsNone(self._verificar(git))
        self.assertEqual(len(self.envios), 2)
        for to, texto in self.envios:
            self.assertIn(to, ("PM-x", "PO"))
            self.assertIn("skill actualizada a %s: relee SKILL.md y " % HEAD_NUEVO,
                          texto)
            self.assertIn("SKILL.md", texto)
            self.assertIn("references/inbox.md", texto)
            self.assertNotIn("dream.py", texto)

    def test_solo_skill_md_cambiada_nombra_skill_md(self):
        git = GitFalso(atras=1, diff="SKILL.md\n")
        self.assertIsNone(self._verificar(git))
        for _, texto in self.envios:
            self.assertEqual(texto,
                             "[aviso] skill actualizada a %s: relee SKILL.md" % HEAD_NUEVO)

    def test_sin_md_cambiados_avisa_igual(self):
        git = GitFalso(atras=1, diff="dream.py\n")
        self.assertIsNone(self._verificar(git))
        for _, texto in self.envios:
            self.assertEqual(texto, "[aviso] skill actualizada a %s: relee SKILL.md "
                                   "(sin cambios en .md)" % HEAD_NUEVO)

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
