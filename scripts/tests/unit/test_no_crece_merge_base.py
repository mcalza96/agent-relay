"""ESTRUCTURA-NO-CRECE-MERGE-BASE: la línea base es el merge-base, no la punta.

Los dos casos usan un repo temporal real: main corta una arista después de que
la rama bifurcara. La rama atrasada que no tocó `capas.txt` sale verde; la rama
que agrega una arista propia sigue roja. El rojo-sin-fix de ambas es por ASERCIÓN:
el cuerpo del test es el de `Capas.test_no_crece` con `REPO` apuntando al temporal,
así que sobre la versión anterior de `test_estructura.py` falla el assert y no
una excepción de API.
"""
import subprocess
import tempfile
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


@integracion
@lento('git real: repo temporal con main y rama divergentes')
class NoCreceMergeBaseTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory(prefix="no-crece-merge-base-")
        self.addCleanup(temporal.cleanup)
        self.repo = Path(temporal.name) / "repo"
        (self.repo / "scripts").mkdir(parents=True)
        self._escribir(FILA_A + FILA_B)
        subprocess.run(["git", "init", "-qb", "main", str(self.repo)],
                       check=True, capture_output=True)
        self._git("config", "user.name", "Fixture")
        self._git("config", "user.email", "fixture@example.invalid")
        self._git("add", "scripts/capas.txt")
        self._git("commit", "-qm", "base")
        self._git("branch", "rama")

    def _git(self, *argv):
        return subprocess.run(["git", "-C", str(self.repo), *argv],
                              check=True, capture_output=True, text=True)

    def _escribir(self, texto):
        (self.repo / "scripts" / "capas.txt").write_text(texto, encoding="utf-8")

    def _crece(self):
        """El cuerpo de `test_no_crece` sobre el repo temporal, sin tocar main."""
        with mock.patch.object(estructura, "REPO", self.repo):
            base = estructura._linea_base_main()
        head = (self.repo / "scripts" / "capas.txt").read_text(encoding="utf-8")
        if base:
            base = base.replace("mailbox/", "messaging/")
        return capas.crece(base, head)

    def _main_corta_una_arista(self):
        self._escribir(FILA_A)
        self._git("add", "scripts/capas.txt")
        self._git("commit", "-qm", "main corta una arista")
        self._git("update-ref", "refs/remotes/origin/main", "HEAD")
        self._git("checkout", "-q", "rama")

    def test_main_corta_una_arista_y_rama_no_la_toca_sale_verde(self):
        self._main_corta_una_arista()
        self.assertEqual(
            self._crece(), [],
            "una rama atrasada que no agrega aristas no hereda el corte de main")

    def test_rama_agrega_una_arista_sale_rojo(self):
        self._main_corta_una_arista()
        self._escribir(FILA_A + FILA_B + FILA_NUEVA)
        self._git("add", "scripts/capas.txt")
        self._git("commit", "-qm", "rama agrega una arista")
        self.assertEqual(self._crece(), ["C1 x -> y"], "la arista propia sigue roja")

    def test_sin_merge_base_conserva_el_comportamiento_actual(self):
        # Sin origin/main no hay línea base: el archivo nuevo se acepta, como hoy.
        with mock.patch.object(estructura, "REPO", self.repo):
            self.assertIsNone(estructura._linea_base_main())
        # Con origin/main pero sin merge-base (repo superficial simulado), se
        # lee la punta de main exactamente como antes del cambio.
        self._git("update-ref", "refs/remotes/origin/main", "HEAD")
        real = subprocess.run

        def sin_merge_base(argv, **kwargs):
            if "merge-base" in argv:
                return subprocess.CompletedProcess(argv, 128, "", "fatal: shallow")
            return real(argv, **kwargs)

        with mock.patch.object(estructura.subprocess, "run", sin_merge_base), \
             mock.patch.object(estructura, "REPO", self.repo):
            self.assertEqual(estructura._linea_base_main(), FILA_A + FILA_B)
