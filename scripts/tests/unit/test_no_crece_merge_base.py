"""ESTRUCTURA-NO-CRECE-MERGE-BASE: la línea base es el merge-base, no la punta.

Los dos casos usan un repo temporal real con `worktree_fixture()` (T1): main
corta una arista después de que la rama bifurcara. La rama atrasada que no tocó
`capas.txt` sale verde; la rama que agrega una arista propia sigue roja. El
rojo-sin-fix de ambas es por ASERCIÓN: el cuerpo del test es el de
`Capas.test_no_crece` con `REPO` apuntando al temporal, así que sobre la versión
anterior de `test_estructura.py` falla el assert y no una excepción de API.
"""
import subprocess
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

import capas
import tests.test_estructura as estructura
from tests.integracion import integracion
from tests.worktree_fixture import lento

FILA_A = "C1 a -> b  # ESTRUCTURA-BASE\n"
FILA_B = "C1 c -> d  # ESTRUCTURA-BASE\n"
FILA_NUEVA = "C1 x -> y  # ESTRUCTURA-BASE\n"


def _sin_merge_base(real):
    """Doble del subprocess del ayudante: merge-base falla, show sigue real."""
    def ejecutar(argv, **kwargs):
        if "merge-base" in argv:
            return types.SimpleNamespace(returncode=128, stdout="", stderr="fatal: shallow")
        return real(argv, **kwargs)
    return ejecutar


@integracion
@lento('git real: repo temporal con main y rama divergentes')
class NoCreceMergeBaseTest(unittest.TestCase):
    def worktree_fixture(self):
        """Repo temporal con main y una rama bifurcada; todo git pasa por aquí."""
        temporal = tempfile.TemporaryDirectory(prefix="no-crece-merge-base-")
        self.addCleanup(temporal.cleanup)
        raiz = Path(temporal.name)
        (raiz / "scripts").mkdir()

        def ejecutar_git(*argv):
            return subprocess.run(["git", "-C", str(raiz), *argv], check=True,
                                  capture_output=True, text=True).stdout.strip()

        ejecutar_git("init", "-qb", "main")
        ejecutar_git("config", "user.name", "Fixture")
        ejecutar_git("config", "user.email", "fixture@example.invalid")
        (raiz / "scripts" / "capas.txt").write_text(FILA_A + FILA_B, encoding="utf-8")
        ejecutar_git("add", "scripts/capas.txt")
        ejecutar_git("commit", "-qm", "base")
        ejecutar_git("branch", "rama")
        return raiz, ejecutar_git

    def _escribir(self, raiz, texto):
        (raiz / "scripts" / "capas.txt").write_text(texto, encoding="utf-8")

    def _crece(self, raiz):
        """El cuerpo de `test_no_crece` sobre el repo temporal, sin tocar main."""
        with mock.patch.object(estructura, "REPO", raiz):
            base = estructura._linea_base_main()
        head = (raiz / "scripts" / "capas.txt").read_text(encoding="utf-8")
        if base:
            base = base.replace("mailbox/", "messaging/")
        return capas.crece(base, head)

    def _main_corta_una_arista(self, raiz, ejecutar_git):
        self._escribir(raiz, FILA_A)
        ejecutar_git("add", "scripts/capas.txt")
        ejecutar_git("commit", "-qm", "main corta una arista")
        ejecutar_git("update-ref", "refs/remotes/origin/main", "HEAD")
        ejecutar_git("checkout", "-q", "rama")

    def test_main_corta_una_arista_y_rama_no_la_toca_sale_verde(self):
        raiz, ejecutar_git = self.worktree_fixture()
        self._main_corta_una_arista(raiz, ejecutar_git)
        self.assertEqual(
            self._crece(raiz), [],
            "una rama atrasada que no agrega aristas no hereda el corte de main")

    def test_rama_agrega_una_arista_sale_rojo(self):
        raiz, ejecutar_git = self.worktree_fixture()
        self._main_corta_una_arista(raiz, ejecutar_git)
        self._escribir(raiz, FILA_A + FILA_B + FILA_NUEVA)
        ejecutar_git("add", "scripts/capas.txt")
        ejecutar_git("commit", "-qm", "rama agrega una arista")
        self.assertEqual(self._crece(raiz), ["C1 x -> y"], "la arista propia sigue roja")

    def test_sin_merge_base_conserva_el_comportamiento_actual(self):
        raiz, ejecutar_git = self.worktree_fixture()
        # Sin origin/main no hay línea base: el archivo nuevo se acepta, como hoy.
        with mock.patch.object(estructura, "REPO", raiz):
            self.assertIsNone(estructura._linea_base_main())
        # Con origin/main pero sin merge-base (repo superficial simulado), se
        # lee la punta de main exactamente como antes del cambio.
        ejecutar_git("update-ref", "refs/remotes/origin/main", "HEAD")
        real = subprocess.run
        with mock.patch.object(estructura.subprocess, "run", _sin_merge_base(real)), \
             mock.patch.object(estructura, "REPO", raiz):
            self.assertEqual(estructura._linea_base_main(), FILA_A + FILA_B)
