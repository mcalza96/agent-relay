"""MOTOR-MERGE-DESDE-GITHUB · el review «Approve» del dueño en GitHub mergea con gate.

Dos candados con `gh` falso y sin red: con aprobación, `close.mergear` se llama
una sola vez con `head=F` (el head revisado cuya fusión F se gatea y se empuja);
sin aprobación, ni merge ni comentario. Todo pasa por `motor.avanzar`, la
cadencia de eventos que ya existe. Los dobles son los de `test_motor_registrar`.
"""
from __future__ import annotations

import contextlib
import json
import unittest
from datetime import datetime
from unittest.mock import patch

import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import close as cierre  # noqa: E402
from worktree import register as registro  # noqa: E402
from worktree import state as nucleo  # noqa: E402
from unit.cli.test_motor_pr_por_pedido import _MotorFixture  # noqa: E402
from unit.worktree.test_motor_registrar import HEAD, PID, SHA, TREE  # noqa: E402

PR = 17
DUEÑO = "owner"  # login del `owner` de `owner/app`


class MergeDesdeGithubTest(_MotorFixture, unittest.TestCase):
    def setUp(self):
        super().setUp()
        self.reviews = []
        self.gh_calls = []
        self.merge_calls = []
        self.comentarios = []

    def _recibo(self, reviews, **campos):
        self.entry.pop("linea", None)  # PR por pedido: sin regla de línea
        self.entry["branch"] = f"dev/{PID}"
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(id=PID, status="delivered", commit=SHA, ticket="T-1",
                     pm="PM-test", pr=PR, pr_head=HEAD,
                     pr_repo="owner/app", pr_branch=f"dev/{PID}",
                     pr_title="T-1", **campos)
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)
        self.reviews = reviews

    def _fila_gate(self):
        """Gate vigente sobre el head: en la base ninguna regla del motor calza."""
        fila = {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
                "proyecto": "app", "ticket": "T-1", "pr": PR, "sha": HEAD,
                "tree": TREE, "resultado": "ok",
                "tests": {"corridos": 3, "fallidos": 0}}
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        with ruta.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila) + "\n")

    def _gh(self, repo, *args):
        self.gh_calls.append(args)
        if args[:2] == ("repo", "view"):
            return "owner/app\n"
        if args[:2] == ("pr", "view"):
            campo = args[args.index("--json") + 1] if "--json" in args else ""
            if campo == "reviews":
                return json.dumps({"reviews": self.reviews})
            return json.dumps({"state": "OPEN", "mergeCommit": None,
                               "headRefOid": HEAD, "headRefName": f"dev/{PID}",
                               "headRepositoryOwner": {"login": DUEÑO},
                               "title": "T-1"})
        if args[:2] == ("pr", "comment"):
            self.comentarios.append(args)
            return ""
        if args[:1] == ("api",):
            return json.dumps({"number": PR, "state": "open",
                               "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
                               "head": {"ref": f"dev/{PID}", "sha": HEAD,
                                        "repo": {"full_name": "owner/app"}},
                               "html_url": f"https://github.com/owner/app/pull/{PR}"})
        raise AssertionError(f"gh inesperado: {args!r}")

    def _mergear(self, root, pedido, pr, db_path, *, head=None, merge_auto=False, **kw):
        self.merge_calls.append((pedido, pr, head, merge_auto))
        # `mergear` cierra el recibo: una sola llamada por pasada sobre el mismo F.
        ruta = nucleo.receipt(root, pedido)
        datos = json.loads(ruta.read_text())
        datos["status"] = "closed"
        inbox.write_request(str(ruta), datos)
        return {"estado": "ok"}

    def _registrar(self, root, pedido, pr, sha, *, via_linea=False):
        raise AssertionError("con aprobación del dueño no se re-registra la PR")

    @contextlib.contextmanager
    def _motor(self, mergear=None):
        with patch.object(pr_watch, "_gh", side_effect=self._gh), \
             patch.object(cierre, "mergear",
                          side_effect=mergear or self._mergear), \
             patch.object(registro, "register_pr", side_effect=self._registrar):
            yield

    def test_aprobacion_del_dueno_mergea_una_sola_vez_sobre_f(self):
        self._recibo([{"state": "APPROVED", "author": {"login": DUEÑO}}])
        self._fila_gate()
        with self._motor():
            self.assertTrue(motor.avanzar(self.root))
            self.assertFalse(motor.avanzar(self.root))
        # `head=F`: el motor entrega el head revisado; `mergear` gatea y empuja F.
        self.assertEqual(self.merge_calls, [(PID, PR, HEAD, True)])
        self.assertEqual(self.comentarios, [])
        self.assertEqual(self._leer()["status"], "closed")

    def test_sin_aprobacion_no_mergea_ni_comenta(self):
        self._recibo([{"state": "COMMENTED", "author": {"login": DUEÑO}}])
        self._fila_gate()
        with self._motor():
            self.assertFalse(motor.avanzar(self.root))
        # El motor consultó reviews: en la base esa lectura no existe (falla aquí,
        # con aserción, no con error de import ni de red).
        self.assertTrue(any(a[:2] == ("pr", "view") and "reviews" in a
                            for a in self.gh_calls), self.gh_calls)
        self.assertEqual(self.merge_calls, [])
        self.assertEqual(self.comentarios, [])

    def test_rojo_devuelve_la_pr_con_comentario_y_sin_marca_de_merge(self):
        self._recibo([{"state": "APPROVED", "author": {"login": DUEÑO}}])
        self._fila_gate()
        def rojo(*args, **kw):
            raise ValueError("gate rojo: test_x falló")
        with self._motor(mergear=rojo):
            self.assertTrue(motor.avanzar(self.root))
        self.assertEqual(len(self.comentarios), 1)
        self.assertIn("🔴", self.comentarios[0][-1])
        self.assertIn("test_x", self.comentarios[0][-1])
        self.assertNotIn("merged_at", self._leer())


if __name__ == "__main__":
    unittest.main()
