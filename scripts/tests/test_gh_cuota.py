"""GH-CUOTA: una `pr list` por pasada, sin `gh repo view` redundante y cuota transitoria.

T1: dobles de `gh` que cuentan llamadas y fallan con rate limit; sin red ni git
reales. El fixture compartido pone `scripts/` en el path, así que este archivo
no agrega `sys.path` a nivel de módulo.
"""
from __future__ import annotations

import json
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from pathlib import Path
from subprocess import CompletedProcess
from unittest.mock import patch

from unit.cli.test_motor_pr_por_pedido import _MotorFixture  # noqa: E402  (pone scripts/ en el path)
from unit.worktree.test_motor_registrar import PID, SHA  # noqa: E402

import board.closes_trailer as cierra_trailer  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.deploy as despliegue  # noqa: E402
import board.launchable as lanzables  # noqa: E402
import worktree.engine as motor  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree.pr_watch import _nombre_de_github  # noqa: E402  (símbolo que agrega el PR: sin él la carga falla en la base)
from worktree import open_pr as abrir_pr; from worktree import state as nucleo; from worktree import register as registro  # noqa: E402

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
LIMITE = "GraphQL: API rate limit already exceeded"
PULL = {"number": 1, "state": "open", "draft": False, "title": "Cambio",
        "base": {"ref": "main", "repo": {"full_name": "o/r"}},
        "head": {"ref": "dev/x", "sha": "a" * 40, "repo": {"full_name": "o/r"}},
        "html_url": "https://github.com/o/r/pull/1"}


def _doble(origin: str, respuesta, llamadas: list):
    """Doble de `subprocess.run`: contesta `git config` y `gh`, sin red ni git."""
    def run(argv, *args, **kwargs):
        if argv[:2] == ["git", "-C"] and argv[3:6] == ["config", "--get", "remote.origin.url"]:
            return CompletedProcess(argv, 0, origin + "\n", "")
        if argv and argv[0] == "gh":
            llamadas.append(tuple(argv[1:]))
            return CompletedProcess(argv, 0, respuesta(argv[1:]), "")
        raise AssertionError(f"comando inesperado: {argv}")
    return run


def _respuesta_pull(args):
    if args[:2] == ("repo", "view"):
        return "otro/r\n"  # señal de que la vía vieja todavía se usó
    if args[:1] == ["api"] and any("pulls?" in a for a in args):
        return json.dumps([[PULL]])
    if args[:1] == ["api"] and args[-1].endswith("/pulls/1"):
        return json.dumps(PULL)
    raise AssertionError(f"gh inesperado: {args}")


class PrListUnaVezTest(unittest.TestCase):
    """Criterio 1: 30 filas derivables comparten una sola consulta de PRs."""

    FILAS = 30

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = Path(self.tmp.name) / "gestion"
        root = self.gestion / "inbox"
        (root / ".lanzar").mkdir(parents=True)
        (root / ".lineas").mkdir()
        (self.gestion / "epic-X" / "tickets").mkdir(parents=True)
        (self.gestion / "epic-X" / "STATUS.md").write_text(
            "# STATUS X\n\n" + CABECERA + "".join(
                f"| T{i} algo | pm/x | - | pending 2026-11-29 | - | - | 2026-11-29 |\n"
                for i in range(self.FILAS)))
        self.addCleanup(patch.stopall)
        self.llamadas = []

    def _gh(self, repo, *args):
        self.llamadas.append(tuple(args))
        if args[:2] == ("pr", "list"):
            return "[]"
        raise AssertionError(f"gh inesperado: {args}")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_lanzables_hace_una_sola_llamada_a_pr_list(self):
        with patch("wakeup.wake_loop.puede_lanzar", return_value=(True, "")), \
             patch.object(pr_watch, "_gh", side_effect=self._gh), \
             patch.object(cierra_trailer, "repo_de", return_value="/repo/falso"), \
             patch.object(cierra_trailer, "leer", return_value=set()):
            filas = lanzables.lanzables(str(self.gestion))
        # RUST-52: the native planner reads PRs from the receipts; no `gh` call at all.
        self.assertEqual(self.llamadas, [])
        self.assertEqual(len(filas), self.FILAS)


class SinRepoViewTest(unittest.TestCase):
    """Criterio 2: el nombre sale del remoto de GitHub; no hay `gh repo view`."""

    def test_pull_identity_pulls_y_repo_sin_repo_view(self):
        for origin in ("git@github.com:o/r.git", "https://github.com/o/r"):
            with self.subTest(origin=origin):
                llamadas = []
                with patch.object(pr_watch.subprocess, "run",
                                  side_effect=_doble(origin, _respuesta_pull, llamadas)):
                    identidad = pr_watch.pull_identity("/repo/falso", 1)
                    nombre, pulls = pr_watch._pulls("/repo/falso", pr_watch._origin_name(origin))
                    repo = despliegue._repo("/repo/falso")
                    # El corto-circuito de `repo view` resuelve por el remoto, no por GraphQL.
                    self.assertEqual(_nombre_de_github("/repo/falso"), "o/r")
                self.assertEqual(identidad["pr_repo"], "o/r")
                self.assertEqual(nombre, "o/r")
                self.assertEqual(len(pulls), 1)
                self.assertEqual(repo, "o/r")
                self.assertFalse(any(a[:2] == ("repo", "view") for a in llamadas), llamadas)

    def test_remoto_no_github_mantiene_la_via_actual(self):
        llamadas = []
        with patch.object(pr_watch.subprocess, "run",
                          side_effect=_doble("https://gitlab.com/o/r",
                                             lambda args: "o/r\n", llamadas)):
            nombre = despliegue._repo("/repo/falso")
        self.assertEqual(nombre, "o/r")
        self.assertTrue(any(a[:2] == ("repo", "view") for a in llamadas), llamadas)


class RateLimitEsperaTest(_MotorFixture, unittest.TestCase):
    """Criterio 3: la cuota agotada es espera `transitorio`, sin `[encargo]`."""

    def _sin_linea(self):
        self.entry.pop("linea", None)
        self.entry["branch"] = f"dev/{PID}"

    def _recibo_pedido(self, **campos):
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(id=PID, status="delivered", commit=SHA, ticket="T-1", pm="PM-test")
        datos.update(campos)
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)

    def _run_que_agota_la_cuota(self, argv, *args, **kwargs):
        if argv[:2] == ["git", "-C"] and argv[3:6] == ["config", "--get", "remote.origin.url"]:
            return CompletedProcess(argv, 0, "git@github.com:owner/app.git\n", "")
        if argv and argv[0] == "gh":
            self.llamadas.append(tuple(argv[1:]))
            return CompletedProcess(argv, 1, "", LIMITE)
        raise AssertionError(f"comando inesperado: {argv}")

    def test_gh_clasifica_rate_limit_como_espera_transitoria(self):
        self.llamadas = []
        with patch.object(pr_watch.subprocess, "run",
                          side_effect=self._run_que_agota_la_cuota):
            with self.assertRaises(nucleo.Espera) as ctx:
                pr_watch._gh("/repo/falso", "api", "repos/owner/app")
        self.assertEqual(ctx.exception.tipo, "transitorio")
        self.assertIn("API rate limit already exceeded", str(ctx.exception))

    def test_registro_con_cuota_agotada_deja_espera_sin_encargo(self):
        self._sin_linea()
        self._recibo_pedido()
        self.llamadas = []
        with patch.object(abrir_pr, "git", side_effect=self._git), \
             patch.object(registro, "register_pr", side_effect=self._registrar), \
             patch.object(pr_watch.subprocess, "run",
                          side_effect=self._run_que_agota_la_cuota):
            self.assertTrue(motor.avanzar(self.root))
        datos = self._leer()
        self.assertEqual(datos["espera"]["tipo"], "transitorio")
        self.assertNotIn("excepcion", datos)
        self.assertEqual(self._encargos(), [])
        self.assertTrue(any(a[:1] == ("api",) for a in self.llamadas), self.llamadas)


if __name__ == "__main__":
    unittest.main()
