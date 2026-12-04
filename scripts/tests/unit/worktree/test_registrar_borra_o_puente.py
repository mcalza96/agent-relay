"""NETO-PYTHON-REGISTRO (D-228/D-229): registrar-pr mide el Python de código.

Un ticket de epic-rust exige neto < 0 en la misma PR; un arreglo del flujo
(`clase: bug`) exige neto <= 0; el resto no se mide. Los tests no cuentan.

Dobles: reales son `pr_boundary._exigir_neto_python`, `_es_epic_rust` y
`register.register_pr` hasta el rojo-sin-fix; falsos son `git` (numstat
inyectado), `_pr_registration`, `_traer_revision`, `_ancestor` y
`_estado_frontera`. Sin suite, sin datos reales.
"""
import contextlib
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from worktree import pr_boundary as frontera_pr  # noqa: E402
from worktree import register as registro  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from worktree import state as nucleo  # noqa: E402

BASE = "a" * 40
HEAD = "b" * 40
MAIN = "c" * 40
PEDIDO = "T-BORRA--PM-test--001"
CODIGO = "scripts/ejemplo/legado.py"
TEST = "scripts/tests/unit/ejemplo/test_legado.py"


def numstat(*filas):
    return "\n".join(f"{mas}\t{menos}\t{ruta}" for mas, menos, ruta in filas)


class BorraOPuenteTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = str(base / "gestion")
        self.root = str(base / "gestion" / "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.gestion, "epic-rust", "tickets"))
        self.project = str(base / "proj")
        os.makedirs(self.project)
        config_local(self.project).write_text('gestion = "../gestion"\n')
        self.ticket("")
        self.touched = [CODIGO, TEST]
        self.numstat = numstat((10, 2, CODIGO))

    def ticket(self, texto, epica="epic-rust"):
        for viejo in Path(self.gestion).glob("epic-*/tickets/T-BORRA.md"):
            viejo.unlink()
        carpeta = Path(self.gestion, epica, "tickets")
        carpeta.mkdir(parents=True, exist_ok=True)
        (carpeta / "T-BORRA.md").write_text("# T-BORRA\n" + texto, encoding="utf-8")

    def entry(self):
        return {"id": "T-BORRA--PM-test--001", "project": self.project,
                "branch": "dev/T-BORRA--PM-test--001", "base": BASE,
                "gestion": self.gestion, "directory": "/wt",
                "session": "ses_borra", "ticket": "T-BORRA", "pm": "PM-test"}

    def recibo(self, entry):
        inbox.write_request(str(nucleo.receipt(self.root, entry.get("id") or PEDIDO)),
                            dict(entry, status="delivered", commit=HEAD))

    def git_falso(self, project, *args):
        if args[:1] == ("config",):
            return "git@github.com:owner/app.git\n"
        if args[:2] == ("fetch", "origin"):
            return ""
        if args == ("rev-parse", "refs/remotes/origin/main"):
            return MAIN
        if args[0] == "merge-base":
            return BASE
        if args[0] == "diff":
            if "--numstat" in args:
                return self.numstat
            return "\n".join(self.touched)
        raise AssertionError(f"git inesperado: {args}")

    def registrar(self, entry=None):
        with self.parches(entry):
            return registro.register_pr(self.root, PEDIDO, 5, HEAD)

    @contextlib.contextmanager
    def parches(self, entry=None):
        entry = self.entry() if entry is None else entry
        self.recibo(entry)
        parches = [
            mock.patch.object(registro, "_entry", return_value=entry),
            mock.patch.object(registro, "_pr_registration",
                              return_value={"pr_head": HEAD, "pr_branch": "dev/q",
                                            "pr_repo": "o/r"}),
            mock.patch.object(registro, "_traer_revision", return_value=None),
            mock.patch.object(registro, "git", side_effect=self.git_falso),
            mock.patch.object(frontera_pr, "_estado_frontera", return_value=None),
            mock.patch.object(frontera_pr, "git", side_effect=self.git_falso),
            mock.patch.object(registro, "_ancestor", return_value=True),
            mock.patch.object(pr_watch, "_gh", side_effect=lambda repo, *a: "owner/app\n"
                              if a[:2] == ("repo", "view") else json.dumps([[]])),
            mock.patch.object(registro, "_rojo_sin_fix",
                              side_effect=ValueError("paso-el-chequeo")),
            mock.patch("gate.queue.encolar",
                       side_effect=AssertionError("el rechazado no corre el gate")),
        ]
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            yield

    def test_epic_rust_con_python_neto_positivo_rechaza(self):
        with self.assertRaisesRegex(ValueError, r"neto \+8 líneas; D-228"):
            self.registrar()

    def test_epic_rust_con_neto_cero_rechaza(self):
        # «queda como puente» ya no exime: el ticket de Rust borra en su PR.
        self.ticket("\n- queda como puente: puente hasta RUST-X\n")
        self.numstat = numstat((5, 5, CODIGO))
        with self.assertRaisesRegex(ValueError, r"neto \+0 líneas; D-228"):
            self.registrar()

    def test_epic_rust_que_borra_python_pasa(self):
        self.numstat = numstat((3, 40, CODIGO), (0, 90, TEST))
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar()

    def test_los_tests_no_cuentan(self):
        self.numstat = numstat((2, 5, CODIGO), (300, 0, TEST), (1, 0, "crates/x/src/lib.rs"))
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar()

    def test_bug_de_otra_epica_no_suma_python(self):
        self.ticket("clase: bug\n", epica="epic-x")
        with self.assertRaisesRegex(ValueError, r"neto \+8 líneas; D-229"):
            self.registrar()
        self.numstat = numstat((4, 4, CODIGO))
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar()

    def test_ticket_de_otra_epica_sin_clase_bug_no_se_mide(self):
        self.ticket("", epica="epic-x")
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar()

    def test_entry_minimo_sin_ticket_ni_id_pasa(self):
        minimo = {"project": self.project}
        self.assertIsNone(frontera_pr._exigir_neto_python(
            minimo, self.project, MAIN, HEAD))
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar(minimo)


if __name__ == "__main__":
    unittest.main()
