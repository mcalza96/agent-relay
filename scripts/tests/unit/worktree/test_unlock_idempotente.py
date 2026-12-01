"""CERRAR-UNLOCK-IDEMPOTENTE: cerrar dos veces no falla por un worktree ya desbloqueado.

`_retirar_worktree` y `_retirar_linea` pasan por el mismo helper de unlock:
ignora solo «is not locked» y propaga cualquier otro error de git. Los tests
usan repos y worktrees reales, por eso la clase está marcada como integración.
"""
import json
import os
import subprocess
import tempfile
import unittest

from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree import lines as dw_lineas  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402


def _git(repo, *args):
    done = subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True)
    if done.returncode:
        raise AssertionError(f"git {' '.join(args)}: {done.stderr.strip()}")
    return done.stdout.strip()


@lento('git real: crea un repo y worktrees temporales para verificar el retiro')
@integracion
class RetiroSinCandadoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "gestion")
        self.project = os.path.join(self.tmp.name, "proyecto")
        os.makedirs(os.path.join(self.root, ".lineas"))
        os.makedirs(self.project)
        _git(self.project, "init", "-q")
        _git(self.project, "config", "user.email", "prueba@example.com")
        _git(self.project, "config", "user.name", "Prueba")
        with open(os.path.join(self.project, "f.txt"), "w", encoding="utf-8") as f:
            f.write("contenido\n")
        _git(self.project, "add", "f.txt")
        _git(self.project, "commit", "-qm", "inicial")

    def _worktree(self, rama):
        directorio = os.path.join(self.tmp.name, "wt-" + rama)
        _git(self.project, "worktree", "add", "-q", "-b", rama, directorio)
        return directorio

    def _assert_retirado(self, directorio):
        self.assertFalse(os.path.exists(directorio), "el directorio del worktree debe desaparecer")
        self.assertNotIn(directorio, _git(self.project, "worktree", "list"))

    def test_retirar_worktree_sin_candado(self):
        directorio = self._worktree("dev-x")
        # Sin `git worktree lock`: el unlock estricto dice «fatal: ... is not locked».
        try:
            dw_nucleo._retirar_worktree(self.project, directorio)
        except ValueError as exc:
            # En la base sin `unlock_tolerante` el unlock revienta: convertirlo en
            # `self.fail` deja un FAIL por aserción (no un ERROR de carga).
            self.fail(f"unlock_tolerante / _retirar_worktree no toleró el worktree sin candado: {exc}")
        self._assert_retirado(directorio)

    def test_retirar_linea_sin_candado(self):
        directorio = self._worktree("pm-x")
        ln = {"id": "x", "linea": "x", "project": self.project,
              "directory": directorio, "branch": "pm-x"}
        try:
            dw_lineas._retirar_linea(self.root, ln, {"estado": "cerrada"}, forzado=False)
        except ValueError as exc:
            # Mismo patrón: en base es FAIL por aserción; con el fix no se atrapa.
            self.fail(f"unlock_tolerante / _retirar_linea no toleró el worktree sin candado: {exc}")
        self._assert_retirado(directorio)
        registro = os.path.join(self.root, ".lineas", "x.json")
        with open(registro, encoding="utf-8") as f:
            self.assertEqual("cerrada", json.load(f).get("estado"))

    def test_unlock_otro_error_se_propaga(self):
        directorio = os.path.join(self.tmp.name, "no-es-worktree")
        os.makedirs(directorio)
        # Error de git distinto de «is not locked»: no debe ser ignorado.
        with self.assertRaises(ValueError) as ctx:
            dw_nucleo._retirar_worktree(self.project, directorio)
        self.assertIn("is not a working tree", str(ctx.exception))
        self.assertNotIn("is not locked", str(ctx.exception))
        self.assertTrue(os.path.isdir(directorio), "un error distinto no debe retirar nada")


if __name__ == "__main__":
    unittest.main()
