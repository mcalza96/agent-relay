"""BORRA-PYTHON: registrar-pr rechaza tocar un legado de epic-rust sin borrarlo
ni declararlo; el ticket de otra épica pasa sin borrar ni declarar (M-175).

Dobles: reales son `register._exigir_borra_python`, `_es_epic_rust` y
`register.register_pr` hasta el rojo-sin-fix; falsos son `git`,
`_pr_registration`, `_traer_revision`, `_ancestor`, `_exigir_frontera` y la
tabla (inyectada, para no depender del inventario vivo). Sin suite, sin datos
reales.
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
LEGADO = "scripts/ejemplo/legado.py"
TEST_LEGADO = "scripts/tests/unit/ejemplo/test_legado.py"
TABLA = {"version": 1, "filas": [{
    "legado": LEGADO, "destino": "relay-ejemplo", "ticket": "RUST-X",
    "borrar": [LEGADO, TEST_LEGADO],
}]}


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
        self.touched = [LEGADO, "scripts/x.py"]
        self.deleted = []

    def ticket(self, texto):
        Path(self.gestion, "epic-rust", "tickets", "T-BORRA.md").write_text(
            "# T-BORRA\n" + texto, encoding="utf-8")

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
            if "--diff-filter=D" in args:
                return "\n".join(self.deleted)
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
            mock.patch.object(frontera_pr, "_tabla_borra_python", return_value=TABLA),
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

    def test_sin_borrado_ni_puente_rechaza_con_rutas_exactas(self):
        with self.assertRaisesRegex(
                ValueError, r"borra en esta PR scripts/ejemplo/legado.py, "
                            r"scripts/tests/unit/ejemplo/test_legado.py"):
            self.registrar()

    def test_con_borrado_de_modulo_y_tests_pasa(self):
        self.touched = [LEGADO, TEST_LEGADO]
        self.deleted = [LEGADO, TEST_LEGADO]
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar()

    def test_con_puente_declarado_en_el_ticket_pasa(self):
        self.ticket("\n- queda como puente: puente hasta RUST-X\n")
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar()

    def test_de_otra_epica_toca_legado_y_pasa(self):
        # Ruta del ticket fuera de epic-rust: no corre el chequeo.
        Path(self.gestion, "epic-rust", "tickets", "T-BORRA.md").unlink()
        ajena = Path(self.gestion, "epic-x", "tickets")
        ajena.mkdir(parents=True)
        (ajena / "T-BORRA.md").write_text("# T-BORRA\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar()
        # Sin ruta, una fila en otra épica tampoco enciende el chequeo.
        (ajena / "T-BORRA.md").unlink()
        Path(self.gestion, "epic-x", "STATUS.md").write_text(
            "| Ticket | Estado | PM | Nota |\n|---|---|---|---|\n"
            "| T-BORRA | pending | PM-test | |\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar()

    def test_entry_minimo_sin_ticket_ni_id_toca_legado_y_pasa(self):
        # El doble del test de equilibrio: `_entry` con solo `project`. Sin
        # ticket ni id no hay épica que exigir: ni KeyError ni borrado forzado.
        minimo = {"project": self.project}
        self.assertIsNone(frontera_pr._exigir_borra_python(
            minimo, self.project, MAIN, HEAD, self.touched, tabla=TABLA))
        # Y en register_pr el flujo sigue hasta la compuerta D-41.
        with self.assertRaisesRegex(ValueError, "paso-el-chequeo"):
            self.registrar(minimo)


if __name__ == "__main__":
    unittest.main()
