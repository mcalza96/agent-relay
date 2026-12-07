"""Fixture compartida de registro de PR: recibos en una gestión temporal y dobles de git/gh.

Salió de `test_motor_registrar` (RUST-65: el motor Python se borró); la usan los
tests de `register.py` que solo necesitan un pedido entregado y los dobles.
"""
import json
import tempfile
from pathlib import Path
from unittest.mock import patch

import messaging.mailbox as inbox
from worktree import state as nucleo
from config_fixture import config_local

SHA = "a" * 40
HEAD = "d" * 40
TREE = "e" * 40
PID = "T-1--PM-test--001"
CREAR = "create"


class RegistroFixture:
    """Gestión temporal con un pedido entregado y dobles de `git`/`gh`; sin `test_*`."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        (Path(self.root) / ".lineas").mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        Path(self.project).mkdir()
        config_local(self.project).write_text(f'gestion = "{self.gestion}"\n')
        (Path(self.project) / ".agent-relay").mkdir(exist_ok=True)
        (Path(self.project) / ".agent-relay" / "proyecto.toml").write_text("motor = true\n")
        self.gitdir = base / "gitdir"
        self.gitdir.mkdir()
        self.linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                      "project": self.project, "branch": "pm/n", "base": "b" * 40,
                      "gestion": str(self.gestion),
                      "directory": str(base / "linea-n"), "status": "open"}
        (Path(self.root) / ".lineas" / "n.json").write_text(json.dumps(self.linea))
        self.entry = {"id": PID, "project": self.project, "branch": "dev/T-1",
                      "base": "b" * 40, "gestion": str(self.gestion),
                      "directory": str(base / "wt"), "session": "ses_T-1",
                      "linea": "n", "ticket": "T-1", "pm": "PM-test"}
        self.github, self.creadas, self.pushes, self.registros = [], [], [], []
        self.addCleanup(patch.stopall)
        patch.object(nucleo, "_entry", lambda root, rid: dict(self.entry)).start()
        patch("core.projects.suelto").start()

    def _recibo(self, pid=PID, **campos):
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(id=pid, status="delivered", commit=SHA, linea="n",
                     ticket=self.entry["ticket"], pm=self.entry["pm"])
        datos.update(campos)
        inbox.write_request(str(nucleo.receipt(self.root, pid)), datos)
        return datos

    def _leer(self, pid=PID):
        return json.loads(nucleo.receipt(self.root, pid).read_text())

    def _encargos(self):
        vistos = []
        for buzon in ("PO", self.entry["pm"]):
            ruta = Path(inbox.path_of(self.root, buzon))
            if ruta.exists():
                vistos += [m for m in inbox.parse(ruta.read_text())
                           if m.text.startswith("[encargo]")]
        return vistos

    def _git(self, repo, *args):
        if args[:1] == ("rev-parse",):
            if args[-1] == "HEAD":
                return HEAD
            if args[1].endswith("^{tree}"):
                return TREE
            if args == ("rev-parse", "--path-format=absolute", "--git-common-dir"):
                return str(self.gitdir)
        if args[:1] == ("config",):
            return "git@github.com:owner/app.git\n"
        if args[:1] in (("fetch",), ("check-ref-format",)):
            return ""
        if args[:1] == ("rev-parse",) and args[1].startswith("refs/"):
            return "c" * 40
        if args[:1] == ("push",):
            self.pushes.append(args)
            return ""
        if args[:2] == ("diff", "--name-only"):
            return ""
        raise AssertionError(f"git inesperado: {args}")

    def _pr_abierta(self, numero=17, sha=HEAD):
        return {"number": numero, "state": "open", "draft": False, "title": "T-1",
                "html_url": f"https://github.com/owner/app/pull/{numero}",
                "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
                "head": {"ref": self.linea["branch"], "sha": sha,
                         "repo": {"full_name": "owner/app"}}}

    def _gh(self, repo, *args):
        if args[:2] == ("repo", "view"):
            return "owner/app\n"
        if args[:1] == ("api",) and any("pulls?" in a for a in args):
            return json.dumps([self.github])
        if len(args) > 1 and args[0] == "pr" and args[1] == CREAR:
            self.creadas.append(args)
            return "https://github.com/owner/app/pull/17\n"
        raise AssertionError(f"gh inesperado: {args}")

    def _registrar(self, root, pedido, numero, sha, *, via_linea=False):
        self.registros.append((pedido, numero, sha, via_linea))
        ruta = nucleo.receipt(root, pedido)
        datos = json.loads(ruta.read_text())
        datos.update(pr=numero, pr_head=sha)
        inbox.write_request(str(ruta), datos)
        return datos
