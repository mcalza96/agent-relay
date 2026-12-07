"""Candados LINEA-PR-CERRADA: `integrar` no re-registra una PR de un ciclo
anterior de la línea (cerrada o mergeada).

- Rojo sin el fix: con un recibo de la línea con `pr` de un ciclo ya
  cerrado, `integrate` re-registra y falla con «el SHA revisado no
  corresponde al head real del PR» (M-1268; `dev_worktree` lo mapea a
  exit 2). Con el fix integra y deja que el PM abra la PR con
  `registrar-pr --linea`, igual que una línea nueva.
- El rework de una PR en revisión sigue re-registrando la misma PR.

Todo con dobles salvo el worktree de la línea, que sale de `worktree_fixture`
(repo plantilla creado una vez y clonado; por eso la fixture es `@integracion`):
`git`, `_entry`, `_idle`, `line`, `_commit`, `_ancestor`, `register_pr`,
`pull_identity` e `inbox.launch_lock` son falsos; reales son `integrate`,
`_pr_abierta_de_linea` y `_pr_sigue_abierta` (lectura de recibos).
"""
import contextlib
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import lines as dw_lineas; from worktree import state as dw_nucleo; from worktree import register as dw_registro  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from integracion import integracion  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402

HEAD = "d" * 40       # cabeza nueva de la línea tras integrar
COMMIT = "e" * 40     # commit entregado del pedido en curso
HEAD_VIEJO = "1" * 40  # head real en GitHub de la PR del ciclo anterior


@integracion
@lento("worktree real del fixture (cp -cR)")
class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        (Path(self.root) / ".lineas").mkdir()
        self.gestion = str(base / "gestion")
        Path(self.gestion).mkdir()
        self.project = str(base / "app")
        worktree_fixture.init_desde_plantilla(self.project)
        self.addCleanup(worktree_fixture.cleanup, self.project)
        self.linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                      "project": self.project, "branch": "pm/n", "base": "b" * 40,
                      "gestion": self.gestion,
                      "directory": self.project, "status": "open"}
        (Path(self.root) / ".lineas" / "n.json").write_text(json.dumps(self.linea))
        self.entry = {"id": "T-1--PM-test--001", "project": self.project,
                      "branch": "dev/T-1", "base": "b" * 40, "gestion": self.gestion,
                      "directory": str(base / "wt"), "session": "ses_T-1",
                      "linea": "n", "ticket": "T-1", "pm": "PM-test"}

    def _recibo(self, pid, **extra):
        data = {k: self.entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(id=pid, status="delivered", commit=COMMIT, linea="n")
        data.update(extra)
        inbox.write_request(str(dw_nucleo.receipt(self.root, pid)), data)
        return data

    def _git_integrate(self, project, *args):
        if args[:1] == ("rev-parse",) and args[-1] == "HEAD":
            return HEAD
        if args[:1] == ("log",) or args[:1] == ("push",):
            return ""
        raise AssertionError(f"git inesperado: {args}")

    def _integrate(self, *, estado_pr="open", sin_filtro=False):
        """Integra con el recibo en curso + un recibo cerrado con `pr` 176.

        `estado_pr`: lo que `pull_identity(require_open=True)` ve de la 176
        ("open" o "closed"). Con `sin_filtro=True` se simula el código
        anterior (sin `_pr_sigue_abierta`): la 176 siempre parece vigente.
        `register_pr` es el doble mínimo del real (`registro.py`: el SHA
        revisado tiene que corresponder al head real del PR).
        """
        self._recibo(self.entry["id"])
        self._recibo("T-0--PM-test--000", status="closed", pr=176)
        vistos = []
        # Head real de la 176 en GitHub: el push de `integrate` lo mueve a
        # HEAD solo si la PR sigue abierta; cerrada no se mueve (M-1268).
        github = {"pr_head": HEAD_VIEJO, "abierta": estado_pr == "open"}

        def git_integrate(project, *args):
            if args[:1] == ("rev-parse",) and args[-1] == "HEAD":
                return HEAD
            if args[:1] == ("push",):
                if github["abierta"]:
                    github["pr_head"] = HEAD
                return ""
            if args[:1] == ("log",):
                return ""
            raise AssertionError(f"git inesperado: {args}")

        def falso_registro(root, pedido, numero, sha, *, via_linea=False):
            vistos.append((pedido, numero, sha, via_linea))
            if sha != github["pr_head"]:
                # registro._pr_registration: el SHA revisado no corresponde
                # al head real del PR (M-1268 → dev_worktree lo mapea a exit 2).
                raise ValueError("el SHA revisado no corresponde al head real del PR")
            ruta = dw_nucleo.receipt(root, pedido)
            data = json.loads(Path(ruta).read_text())
            data.update(pr=numero, pr_head=sha)
            inbox.write_request(str(ruta), data)
            return data

        def identidad(project, number, *, require_open=False):
            if number == 176 and require_open and estado_pr != "open":
                raise ValueError("el PR ya no está abierto para revisión")
            return {"pr": number, "pr_repo": "owner/app",
                    "pr_branch": "pm/n", "pr_head": github["pr_head"]}

        filtros = [patch.object(pr_watch, "pull_identity", side_effect=identidad)]
        if sin_filtro:
            # Código anterior (sin `_pr_sigue_abierta`): la 176 siempre
            # parece vigente y el registro falla como en M-1268.
            filtros = [patch.object(dw_lineas, "_pr_sigue_abierta", return_value=True)]
        with patch.object(inbox, "launch_lock", return_value=contextlib.nullcontext()), \
             patch.object(dw_lineas, "_entry", return_value=self.entry), \
             patch.object(dw_lineas, "_idle", return_value=None), \
             patch.object(dw_lineas, "line", return_value=self.linea), \
             patch.object(dw_lineas, "_commit", return_value=COMMIT), \
             patch.object(dw_lineas, "_integrar_en_linea", return_value={"head": HEAD}), \
             patch.object(dw_lineas, "git", side_effect=git_integrate), \
             patch.object(dw_registro, "register_pr", side_effect=falso_registro), \
             filtros[0]:
            try:
                data = dw_lineas.integrate(self.root, self.entry["id"], "db")
            except ValueError as exc:
                return None, vistos, exc
            return data, vistos, None


class LineaPrCerradaTest(Fixture):
    def test_pr_cerrada_no_se_reregistra_e_integra(self):
        data, vistos, _ = self._integrate(estado_pr="closed")
        self.assertEqual(vistos, [])
        self.assertEqual(data["linea_integrada"], HEAD)
        self.assertNotIn("pr", data)

    def test_rojo_sin_fix_reregistra_y_falla_como_m1268(self):
        _, vistos, exc = self._integrate(estado_pr="closed", sin_filtro=True)
        self.assertIsNotNone(exc)
        self.assertIn("no corresponde al head real", str(exc))
        self.assertEqual(vistos, [(self.entry["id"], 176, HEAD, True)])

    def test_rework_de_pr_en_revision_reregistra_la_misma(self):
        data, vistos, _ = self._integrate(estado_pr="open")
        self.assertEqual(vistos, [(self.entry["id"], 176, HEAD, True)])
        self.assertEqual((data["pr"], data["pr_head"]), (176, HEAD))

    def test_pr_no_verificable_procede_como_antes(self):
        with patch.object(pr_watch, "pull_identity",
                          side_effect=ValueError("gh api: red caída")):
            self._recibo(self.entry["id"])
            self._recibo("T-0--PM-test--000", status="closed", pr=176)
            with patch.object(inbox, "launch_lock",
                              return_value=contextlib.nullcontext()), \
                 patch.object(dw_lineas, "_entry", return_value=self.entry), \
                 patch.object(dw_lineas, "_idle", return_value=None), \
                 patch.object(dw_lineas, "line", return_value=self.linea), \
                 patch.object(dw_lineas, "_commit", return_value=COMMIT), \
                 patch.object(dw_lineas, "_integrar_en_linea", return_value={"head": HEAD}), \
                 patch.object(dw_lineas, "git", side_effect=self._git_integrate), \
                 patch.object(dw_registro, "register_pr",
                              side_effect=AssertionError("decide register_pr")):
                with self.assertRaisesRegex(AssertionError, "decide register_pr"):
                    dw_lineas.integrate(self.root, self.entry["id"], "db")


if __name__ == "__main__":
    unittest.main()
