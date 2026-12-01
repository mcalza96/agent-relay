"""Candados SKILL-SIGUE-MAIN: la skill instalada sigue a main sin mergear.

Un avance de `origin/main` hecho fuera de `mergear` (merge a mano) llega a la
skill en el próximo tick del reloj del check (evento de despertar): el
consumidor propio `relay skill_al_dia <inbox>` llama una sola vez por tick a
`skill_al_dia.sincronizar()` (fetch + `verificar()`, único punto de avance,
fast-forward limpio D-3b); `mergear` pasa por el mismo punto. Con P2 solo se
instala el árbol más nuevo con gate verde `completa`, y si main va más allá
avisa una vez «retenida en <sha12>»; `--forzar` llega a origin/main. Con
cambios locales, otra rama o divergencia no se toca nada y el PO recibe un
solo aviso por sha (la segunda pasada con el mismo sha no repite).

Sin procesos ni red reales (protocolo-tests M-49): doble de git en
`skill_al_dia._corre` y en `dw_cierre.git`, doble de `inbox.send` y de
`install.skill_dir`. La cierre del loop en producción va en el reporte.
"""
import os
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest.mock import patch

import sweep.sweep as barrido  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import dist.install as install  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import sweep.skill_sync as skill_al_dia  # noqa: E402
import sweep.watch as vigilar  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402

VIEJO = "a" * 40
NUEVO = "b" * 40
OTRO = "c" * 40


class SkillGit:
    """Doble de `git -C <skill>`: guarda llamadas y simula el clon y su remoto."""

    def __init__(self, head=VIEJO, remoto=VIEJO, rama="main", limpio=True,
                 adelante=0, falla_fetch=None, falla_merge=None):
        self.head = head
        self.remoto = remoto
        self.rama = rama
        self.limpio = limpio
        self.adelante = adelante
        self.falla_fetch = falla_fetch
        self.falla_merge = falla_merge
        self.llamadas = []

    def __call__(self, skill, *args):
        a = list(args)
        self.llamadas.append(tuple(a))
        if a == ["fetch", "origin", "main"]:
            if self.falla_fetch:
                raise ValueError("git fetch: %s" % self.falla_fetch)
            return ""
        if a == ["rev-parse", "--git-dir"]:
            return ".git"
        if a == ["rev-parse", "refs/remotes/origin/main"]:
            return self.remoto
        if a == ["rev-parse", "HEAD"]:
            return self.head
        if a == ["rev-parse", "--abbrev-ref", "HEAD"]:
            return self.rama
        if a == ["status", "--porcelain"]:
            return "" if self.limpio else " M archivo"
        if a[:2] == ["rev-list", "--count"]:
            rango = a[2]
            if rango == f"{self.head}..{self.remoto}":
                return "1" if self.head != self.remoto else "0"
            if rango == f"{self.remoto}..{self.head}":
                return str(self.adelante)
        if a[:2] == ["merge", "--ff-only"]:
            if self.falla_merge:
                raise ValueError("git merge --ff-only: %s" % self.falla_merge)
            self.head = self.remoto  # el fast-forward limpio deja la skill en origin/main
            return ""
        if a[:2] == ["diff", "--name-only"]:
            return "SKILL.md\n"
        raise AssertionError(f"git inesperado en la skill: {a!r}")


class SkillSigueMainTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.root = str(base / "inbox")
        os.makedirs(self.root)
        self.skill = str(base / "skill-instalada")
        os.makedirs(self.skill)
        self.repo = str(base)
        self.avisos = []

    def _send(self, root, to, sender, text):
        self.avisos.append((to, sender, text))
        return "M-1"

    def _preparar(self, git):
        """Cablea los dobles del barrido y del punto único (sin procesos reales)."""
        parches = [
            patch.object(wake_nucleo, "repo_arg", side_effect=lambda p: p),
            patch.object(wake_nucleo, "mailbox_root", return_value=self.root),
            patch.object(pm_sessions, "registry", return_value={}),
            patch.object(inbox, "pause", return_value=None),
            patch.object(inbox, "send", side_effect=self._send),
            patch.object(install, "skill_dir", return_value=Path(self.skill)),
            patch.object(skill_al_dia, "_corre", git),
            patch.object(skill_al_dia, "_es_binario", return_value=False),
            patch.object(skill_al_dia, "_buzones", return_value=[]),
            patch.object(dw_cierre, "git", git),
        ]
        for p in parches:
            p.start()
            self.addCleanup(p.stop)

    def _avisos_po(self):
        return [texto for to, _sender, texto in self.avisos if to == "PO"]

    # -- rojo sin el fix: avance sin mergear --------------------------------

    def test_pasada_del_barrido_trae_la_skill_al_sha_nuevo(self):
        git = SkillGit(head=VIEJO, remoto=VIEJO)
        self._preparar(git)
        git.remoto = NUEVO  # el fetch trae un sha nuevo; nadie mergeó
        salidas = barrido.barrer(self.repo)
        self.assertEqual(git.head, NUEVO)
        self.assertEqual(git.llamadas.count(("fetch", "origin", "main")), 1)
        self.assertEqual(self.avisos, [])  # avance limpio: sin [bloqueo]
        self.assertFalse(any(s.startswith("skill-al-dia:") for s in salidas))

    def test_fetch_falla_el_barrido_sigue_y_deja_linea_en_el_log(self):
        git = SkillGit(head=VIEJO, remoto=NUEVO, falla_fetch="network down")
        self._preparar(git)
        salidas = barrido.barrer(self.repo)
        self.assertEqual(git.head, VIEJO)
        lineas = [s for s in salidas if s.startswith("skill-al-dia:")]
        self.assertEqual(len(lineas), 1)
        self.assertIn("fetch", lineas[0])

    # -- D-3b: bloqueo, un aviso por sha ------------------------------------

    def test_cambios_locales_no_mueven_la_skill_y_avisan_una_sola_vez_por_sha(self):
        git = SkillGit(head=VIEJO, remoto=VIEJO, limpio=False)
        self._preparar(git)
        git.remoto = NUEVO
        salidas1 = barrido.barrer(self.repo)
        salidas2 = barrido.barrer(self.repo)  # misma sha: no repite el aviso
        self.assertEqual(git.head, VIEJO)
        self.assertEqual(git.llamadas.count(("fetch", "origin", "main")), 2)
        avisos = self._avisos_po()
        self.assertEqual(len(avisos), 1)
        self.assertIn("[bloqueo]", avisos[0])
        self.assertIn("cambios locales", avisos[0])
        # El log del barrido sí deja una línea por pasada (best-effort).
        self.assertEqual(len([s for s in salidas1 + salidas2
                              if s.startswith("skill-al-dia:")]), 2)

    def test_divergencia_no_mueve_la_skill_y_avisa(self):
        git = SkillGit(head=VIEJO, remoto=NUEVO, adelante=1)
        self._preparar(git)
        barrido.barrer(self.repo)
        self.assertEqual(git.head, VIEJO)
        self.assertEqual(len(self._avisos_po()), 1)
        self.assertIn("divergencia", self._avisos_po()[0])

    def test_otra_rama_no_mueve_la_skill_y_avisa(self):
        git = SkillGit(head=VIEJO, remoto=NUEVO, rama="feature")
        self._preparar(git)
        barrido.barrer(self.repo)
        self.assertEqual(git.head, VIEJO)
        self.assertEqual(len(self._avisos_po()), 1)
        self.assertIn("otra rama", self._avisos_po()[0])

    def test_sha_nuevo_si_vuelve_a_avisar(self):
        git = SkillGit(head=VIEJO, remoto=VIEJO, limpio=False)
        self._preparar(git)
        git.remoto = NUEVO
        barrido.barrer(self.repo)
        git.remoto = OTRO
        barrido.barrer(self.repo)
        self.assertEqual(git.head, VIEJO)
        self.assertEqual(len(self._avisos_po()), 2)

    # -- cableado: una vez por pasada, mergear por el mismo punto ------------

    def test_sincroniza_una_sola_vez_por_pasada_no_por_proyecto(self):
        git = SkillGit(head=VIEJO, remoto=NUEVO)
        self._preparar(git)
        registros = {"PM-a": {"id": "a", "harness": "alpha"},
                     "PM-b": {"id": "b", "harness": "beta"}}

        class FakeH:
            def __init__(inner, nombre):
                inner.nombre = nombre

        def cargar(_adapters, nombre):
            return types.SimpleNamespace(crear=lambda root: FakeH(nombre),
                                         propios_barrido=lambda repo: ())

        llamadas = []
        with (patch.object(pm_sessions, "registry", return_value=registros),
              patch.object(inbox, "messages", return_value=[
                  types.SimpleNamespace(unread=False)]),
              patch.object(barrido.harness, "cargar", side_effect=cargar),
              patch.object(despertar, "despertar", return_value=(0, "woke")),
              patch.object(vigilar, "ciclo", side_effect=lambda h, root, **kw: None),
              patch.object(skill_al_dia, "sincronizar",
                           side_effect=lambda **kw: llamadas.append(kw) or None)):
            barrido.barrer(self.repo)
        self.assertEqual(len(llamadas), 1)
        self.assertEqual(llamadas[0], {"raiz_buzon": self.root})

    def test_mergear_trae_la_skill_al_dia_por_el_mismo_punto(self):
        git = SkillGit(head=VIEJO, remoto=VIEJO)
        self._preparar(git)
        git.remoto = NUEVO
        head = dw_cierre._actualizar_skill_instalada(self.root, "PM-x", pr=1)
        self.assertEqual(head, NUEVO)
        self.assertEqual(git.head, NUEVO)
        self.assertEqual(git.llamadas.count(("fetch", "origin", "main")), 1)
        self.assertEqual(self.avisos, [])


if __name__ == "__main__":
    unittest.main()
