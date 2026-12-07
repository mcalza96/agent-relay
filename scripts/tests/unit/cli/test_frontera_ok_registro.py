"""FRONTERA-OK-REGISTRO: el OK del dueño entra solo por `registrar-pr --candados-ok`.

Rojo sin el fix: un head con una entrada nueva en `frontera.txt` y
`--candados-ok "OK del dueño M-1: x"` se registraba rechazado, porque
`registrar-pr` no pasaba el motivo. Sin el OK, la misma PR sigue rechazada.
El motivo queda en el recibo con el mismo chokepoint que `mergear`.
Sin git, gate ni procesos reales: los dobles materializan el head del PR.
"""
from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parents[2]
import gate.boundary as frontera  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import approvals as dw_aprobaciones  # noqa: E402
from worktree import pr_boundary as dw_frontera_pr  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from worktree import register as dw_registro  # noqa: E402
from integracion import integracion  # noqa: E402 -- RUST-61: candados_stamp decide en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: candados_stamp decide en el binario real

BASE = "a" * 40
HEAD = "b" * 40
MAIN = "c" * 40
OK = "OK del dueño M-1: x"

_REGLA = Path(frontera.__file__).read_text(encoding="utf-8")
_DEUDA_BASE = "R4 adapters/tecnico/base.py:publico  # BASE\n"
_DEUDA_HEAD = _DEUDA_BASE + "R4 adapters/tecnico/nuevo.py:publico  # NUEVA\n"
_HARNESS = "MARCAS = ()\ndef crear(root): pass\n"
_CONTENIDO = {
    "scripts/gate/boundary.py": _REGLA,
    "scripts/frontera.txt": _DEUDA_HEAD,
    "scripts/harness.py": "_PRIMITIVA_CAPACIDAD = {'estado': 'B'}\n",
    "adapters/tecnico/harness.py": _HARNESS,
    "adapters/tecnico/base.py": "def publico(): pass\n",
    "adapters/tecnico/nuevo.py": "def publico(): pass\n",
}


@integracion  # RUST-61: registrar con ok sella candados en el binario real
@lento("candados_stamp en el binario relay")
class FronteraOkRegistroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = base / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / "archivo").mkdir()
        self.project = base / "app"
        (self.project / "scripts").mkdir(parents=True)
        # El checkout real trae el mecanismo: sin él la frontera se salta.
        (self.project / "scripts" / "frontera.txt").write_text(_DEUDA_HEAD, encoding="utf-8")
        self.entry = {
            "id": "T-FOK--PM-test--001", "project": str(self.project),
            "ticket": "T-FOK", "gestion": str(self.gestion),
            "branch": "dev/T-FOK", "base": BASE,
            "directory": str(base / "wt"), "session": "ses_T-FOK",
        }
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(status="delivered", commit=MAIN)
        inbox.write_request(str(dw_nucleo.receipt(self.root, self.entry["id"])), datos)
        self.observado = {"pr": 7, "pr_repo": "owner/app", "pr_branch": "pm/n", "pr_head": HEAD}
        self.exigidas = []
        self.real_exigir = dw_registro._exigir_frontera

    def exigir(self, *args, **kwargs):
        self.exigidas.append((args, kwargs))
        return self.real_exigir(*args, **kwargs)

    def git_frontera(self, project, *args):
        if args[:3] == ("diff", "-M", "--name-status"):
            return ""  # sin renames: el diff de este doble no mueve archivos
        if args[:1] == ("merge-base",):
            return BASE
        if args == ("show", f"{BASE}:scripts/frontera.py"):
            return _REGLA
        if args == ("show", f"{BASE}:scripts/frontera.txt"):
            return _DEUDA_BASE
        if args[:2] == ("worktree", "add"):
            arbol = Path(args[3])
            for rel, texto in _CONTENIDO.items():
                destino = arbol / rel
                destino.parent.mkdir(parents=True, exist_ok=True)
                destino.write_text(texto, encoding="utf-8")
            return ""
        if args[:2] == ("worktree", "remove"):
            return ""
        raise AssertionError(f"git inesperado en frontera: {args}")

    def git_registro(self, project, *args):
        if args[:1] == ("config",):
            return "git@github.com:owner/app.git\n"  # PR-UNICA-POR-CABEZA: origin válido
        if args[:2] == ("fetch", "origin"):
            return ""
        if args == ("rev-parse", "refs/remotes/origin/main"):
            return MAIN
        if args[:2] == ("diff", "--name-only"):  # FILES-NO-JUEZ: archivos del recibo
            return ""
        if args[0] == "rev-parse" and args[1].endswith("^{tree}"):  # VEREDICTO-POR-ARBOL: árbol a consultar
            return "f" * 40
        raise AssertionError(f"git inesperado en registro: {args}")

    def _registrar(self, motivo):
        """`register_pr` con todas las guardias dobladas menos la frontera."""
        parches = [
            mock.patch.object(dw_registro, "_entry", return_value=self.entry),
            mock.patch.object(dw_registro, "_pedidos_de_pr", return_value=[]),
            mock.patch.object(dw_registro, "_pr_registration", return_value=self.observado),
            mock.patch.object(dw_registro, "git", side_effect=self.git_registro),
            mock.patch.object(dw_registro, "_traer_revision", return_value=None),
            mock.patch.object(dw_registro, "_cambia_matriz_harness", return_value=False),
            mock.patch.object(dw_registro, "_rechazo_congela", return_value=None),
            mock.patch.object(dw_registro, "_exigir_frontera", side_effect=self.exigir),
            mock.patch.object(dw_registro, "_ancestor", return_value=True),
            mock.patch.object(dw_registro, "_rojo_sin_fix", return_value=None),
            mock.patch("board.status.frenar", return_value=("ok", "")),
            mock.patch("gate.queue.encolar", return_value={"id": "G-9"}),
            mock.patch("worktree.register._cupo_despliegue", return_value=1),
            mock.patch("worktree.register._aviso_despliegue", return_value=""),
            mock.patch.object(pr_watch, "pull_identity", return_value={"pr_head": HEAD}),
            mock.patch.object(pr_watch, "_gh", side_effect=lambda repo, *a: "owner/app\n"
                              if a[:2] == ("repo", "view") else json.dumps([[]])),
            mock.patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()),
            mock.patch.object(dw_aprobaciones, "_sesion_firma", return_value=None),
            mock.patch.object(dw_registro, "_avisar_pr_al_po", return_value=None),
            mock.patch.object(dw_frontera_pr, "git", side_effect=self.git_frontera),
            mock.patch.object(dw_frontera_pr, "_commit", side_effect=lambda _p, r: r),
        ]
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            return dw_registro.register_pr(
                str(self.root), self.entry["id"], 7, HEAD, candados_ok=motivo)

    def test_entrada_nueva_con_ok_del_dueno_se_registra_y_queda_en_el_recibo(self):
        """Rojo sin el fix: hoy `registrar-pr` no pasa el motivo y rechaza la PR."""
        recibo = self._registrar(OK)
        self.assertEqual(recibo["pr_head"], HEAD)
        self.assertEqual(recibo["candados_ok"], OK)
        self.assertEqual(recibo["archivos_diff"], [])  # FILES-NO-JUEZ: alcance visible
        guardado = json.loads(dw_nucleo.receipt(self.root, self.entry["id"]).read_text())
        self.assertEqual(guardado["candados_ok"], OK)
        self.assertEqual(len(self.exigidas), 1)
        self.assertEqual(self.exigidas[0],
                         ((str(self.project), MAIN, HEAD, OK), {}))

    def test_entrada_nueva_sin_ok_sigue_rechazada(self):
        with self.assertRaisesRegex(ValueError, "sin OK del dueño"):
            self._registrar(None)
        self.assertNotIn("pr", json.loads(
            dw_nucleo.receipt(self.root, self.entry["id"]).read_text()))
        self.assertEqual(len(self.exigidas), 1)
        self.assertEqual(self.exigidas[0][0], (str(self.project), MAIN, HEAD, None))

    def test_cli_registrar_pr_pasa_el_ok(self):
        import cli.dev_worktree as dev_worktree
        llamadas = []

        def falso(*args, **kwargs):
            llamadas.append((args, kwargs))
            return {"id": self.entry["id"], "status": "ok"}

        with mock.patch.object(dw_registro, "register_pr", side_effect=falso), \
             contextlib.redirect_stdout(io.StringIO()):
            codigo = dev_worktree.main([
                "registrar-pr", str(self.root), "--pedido", self.entry["id"],
                "--pr", "7", "--sha", HEAD, "--candados-ok", OK])
        self.assertEqual(codigo, 0)
        self.assertEqual(len(llamadas), 1)
        self.assertEqual(llamadas[0][1]["candados_ok"], OK)


if __name__ == "__main__":
    unittest.main()
