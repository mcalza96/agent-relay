"""PR-UNICA-POR-CABEZA: a lo más una PR abierta por ticket o por cabeza.

Candados de `register_pr` (la PR abierta a mano), con dobles de `git`,
`pr_watch.gh`, lanzamientos y recibos en un tmp. Sin red, sin procesos y sin
reloj. La apertura por el motor (`asegurar`) vive en Rust (RUST-65):
`relay-engine/tests/motor_pr_unica.rs`.
"""
from __future__ import annotations

import contextlib
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import open_pr as abrir_pr; from worktree import state as nucleo; from worktree import register as registro  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CANDADO_GLOBAL = True  # test_un_solo_lugar_cierra_por_reemplazo recorre scripts/

TICKET = "PR-UNICA"
OTRO = "OTRO-PR-UNICA"
PM = "PM-test"
A = f"{TICKET}--{PM}--20261128133015-94486"
B = f"{TICKET}--{PM}--20261128141603-57832"
C = f"{TICKET}--{PM}--20261128143157-36695"
D = f"{OTRO}--{PM}--20261128150000-11111"
BASE = "0" * 40
HEAD_A = "a" * 40
HEAD_B = "b" * 40
HEAD_C = "c" * 40
HEAD_D = "d" * 40
P624, P625, P627, P628, P631 = 624, 625, 627, 628, 631
LINEA = "n"


class Alcanzado(Exception):
    """Sentinela: `register_pr` pasó el chequeo nuevo y siguió su camino."""


class Base(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="pr-unica-")
        self.addCleanup(tmp.cleanup)
        raiz = Path(tmp.name)
        self.root = str(raiz / "gestion" / "inbox")
        Path(self.root, ".lanzar").mkdir(parents=True)
        Path(self.root, ".lineas").mkdir()
        self.gestion = raiz / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(raiz / "app")
        Path(self.project).mkdir()
        config_local(self.project).write_text(f'gestion = "{self.gestion}"\n')
        (Path(self.project) / ".agent-relay").mkdir(exist_ok=True)
        self.entries = {}
        for pid, ticket in ((A, TICKET), (B, TICKET), (C, TICKET), (D, OTRO)):
            self.entries[pid] = {
                "id": pid, "ticket": ticket, "pm": PM, "project": self.project,
                "branch": "dev/" + pid, "base": BASE,
                "directory": str(raiz / ("wt-" + pid)),
                "gestion": str(self.gestion), "session": "ses_" + pid,
            }
        self.head = HEAD_B
        self.pulls = []
        self.creadas, self.cerradas, self.pushes = [], [], []
        self.consultas_pulls = []
        self.falla_close = False
        self.proxima_pr = P631
        self.addCleanup(patch.stopall)
        self._escribir_log()
        patch.object(nucleo, "_entry", side_effect=self._entry).start()
        patch.object(abrir_pr, "git", side_effect=self._git).start()
        patch.object(pr_watch, "_gh", side_effect=self._gh).start()

    # --- dobles ---------------------------------------------------------
    def _escribir_log(self):
        Path(self.root, ".lanzar", "log").write_text(
            "\n".join(json.dumps(dict(e)) for e in self.entries.values()) + "\n",
            encoding="utf-8")

    def _entry(self, root, pid):
        return dict(self.entries[pid])

    def _git(self, repo, *args):
        if args[:1] == ("rev-parse",) and args[-1] == "HEAD":
            return self.head
        if args[:1] == ("config",):
            return "git@github.com:owner/app.git\n"
        if args[:2] == ("push", "origin"):
            self.pushes.append(args)
            return ""
        if args[:1] in (("fetch",), ("check-ref-format",)):
            return ""
        raise AssertionError(f"git inesperado en el doble: {args}")

    def _pull(self, numero, rama, sha):
        return {"number": numero, "state": "open", "draft": False, "title": TICKET,
                "html_url": f"https://github.com/owner/app/pull/{numero}",
                "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
                "head": {"ref": rama, "sha": sha,
                         "repo": {"full_name": "owner/app"}}}

    def _gh(self, repo, *args):
        if args[:2] == ("repo", "view"):
            return "owner/app\n"
        if args[:1] == ("api",) and any("pulls?" in a for a in args):
            self.consultas_pulls.append(args)
            return json.dumps([self.pulls])  # una página, sin red
        if args[:2] == ("pr", "create"):
            self.creadas.append(args)
            numero = self.proxima_pr
            self.proxima_pr += 1
            self.pulls.append(self._pull(numero, args[args.index("--head") + 1], self.head))
            return f"https://github.com/owner/app/pull/{numero}\n"
        if args[:2] == ("pr", "close"):
            self.cerradas.append(args)
            if self.falla_close:
                raise ValueError("gh: red caída")
            self.pulls = [p for p in self.pulls if p["number"] != int(args[2])]
            return ""
        raise AssertionError(f"gh inesperado en el doble: {args}")

    # --- ayuda ----------------------------------------------------------
    def _recibo(self, pid, **campos):
        e = self.entries[pid]
        datos = {"id": pid, "project": e["project"], "branch": e["branch"],
                 "base": e["base"], "gestion": e["gestion"],
                 "directory": e["directory"], "session": e["session"],
                 "status": "delivered", "commit": self.head, "ticket": e["ticket"]}
        datos.update(campos)
        inbox.write_request(str(nucleo.receipt(self.root, pid)), datos)
        return datos

    def _cierre(self, numero, pedido=B):
        return ("pr", "close", str(numero), "--comment",
                f"reemplazada por el pedido {pedido} (PR-UNICA-POR-CABEZA)")

    def _parches_registro(self):
        from worktree import batch
        return (patch.object(registro, "_entry", side_effect=self._entry),
                patch.object(registro, "git", side_effect=self._git),
                patch.object(batch, "exigir_listo", return_value=None),
                patch.object(registro, "_pedidos_de_pr", return_value=[]),
                patch.object(registro, "_pr_registration", side_effect=Alcanzado))


class RegistroTest(Base):
    """La PR abierta a mano también pasa por la regla, antes del gate."""

    def test_register_pr_rechaza_pr_manual_con_otra_viva(self):
        self._recibo(A, status="delivered", commit=HEAD_A)
        self.pulls.append(self._pull(P625, self.entries[A]["branch"], HEAD_A))
        self._recibo(B, pr=P631, commit=HEAD_B)
        self.pulls.append(self._pull(P631, self.entries[B]["branch"], HEAD_B))
        with contextlib.ExitStack() as pila:
            for parche in self._parches_registro():
                pila.enter_context(parche)
            with self.assertRaises((ValueError, Alcanzado)) as contexto:
                registro.register_pr(self.root, B, P631, HEAD_B)
        self.assertIsInstance(contexto.exception, ValueError,
                              "register_pr no rechazó la PR manual con otra viva: "
                              "llegó a _pr_registration sin exigir_unica")
        mensaje = str(contexto.exception)
        self.assertIn(str(P625), mensaje)
        self.assertIn(A, mensaje)
        self.assertEqual(self.cerradas, [])

    def test_register_pr_retira_la_del_superseded(self):
        self._recibo(A, status="superseded", superseded_by=B, commit=HEAD_A)
        self.pulls.append(self._pull(P625, self.entries[A]["branch"], HEAD_A))
        self._recibo(B, pr=P631, commit=HEAD_B)
        self.pulls.append(self._pull(P631, self.entries[B]["branch"], HEAD_B))
        with contextlib.ExitStack() as pila:
            for parche in self._parches_registro():
                pila.enter_context(parche)
            with self.assertRaises(Alcanzado):
                registro.register_pr(self.root, B, P631, HEAD_B)
        self.assertIn(self._cierre(P625), self.cerradas)


class DoctrinaTest(Base):
    def test_un_solo_lugar_cierra_por_reemplazo(self):
        scripts = Path(abrir_pr.__file__).resolve().parents[1]
        literales = [ruta.relative_to(scripts).as_posix()
                     for ruta in scripts.rglob("*.py")
                     if "tests" not in ruta.relative_to(scripts).parts
                     and "PR-UNICA-POR-CABEZA" in ruta.read_text(encoding="utf-8")]
        self.assertEqual(literales, ["worktree/open_pr.py"])
        self.assertIn("exigir_unica",
                      (scripts / "worktree" / "register.py").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
