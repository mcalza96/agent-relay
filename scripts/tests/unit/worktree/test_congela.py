"""Candados T-CONGELA: línea congelada con PR registrado + aviso con todos los pedidos.

- `integrar` rechaza si la línea tiene PR registrado (mensaje dice qué PR la
  congela), sin mutar el recibo; sin PR registrado integra igual que antes.
- El aviso «PR listo» de `registrar-pr` lista TODOS los pedidos de la línea
  (E4: anuncio parcial con la línea de 4 tickets).

Todo con dobles salvo el worktree de la línea, que sale de `worktree_fixture`
(repo plantilla creado una vez y clonado; por eso la clase es `@integracion`):
`dw_lineas._entry`, `dw_nucleo.line`, `dw_lineas.git` y `dw_nucleo.git`,
`dw_lineas._integrar_en_linea`, `dw_lineas._idle`, `dw_lineas._on_line`,
`inbox.launch_lock`, `inbox.send` y `pr_watch._already_delivered` son falsos;
reales son `integrate` (camino de rechazo y de integra ya aplicada),
`_pr_de_linea`, `_line_requests` y `_avisar_pr_al_po` (lectura y texto).
"""
import contextlib
import json
import os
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


@integracion
@lento("worktree real del fixture (cp -cR)")
class CongelaTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        base = Path(self.temp.name)
        self.root = str(base / "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.root, ".lineas"))
        self.gestion = str(base / "gestion")
        os.makedirs(self.gestion)
        self.project = str(base / "repo")
        worktree_fixture.init_desde_plantilla(self.project)
        self.addCleanup(worktree_fixture.cleanup, self.project)
        linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                 "project": self.project, "branch": "pm/n", "base": "b" * 40,
                 "gestion": self.gestion, "directory": self.project,
                 "status": "open"}
        Path(self.root, ".lineas", "n.json").write_text(json.dumps(linea))
        self.base_entry = {"project": self.project, "branch": "dev/X",
                           "base": "b" * 40, "gestion": self.gestion,
                           "directory": "/wt", "session": "ses_X",
                           "linea": "n", "ticket": "T-1", "pm": "PM-test"}

    def tearDown(self):
        self.temp.cleanup()

    def _entry(self, pid):
        return dict(self.base_entry, id=pid, branch=f"dev/{pid}",
                    session=f"ses_{pid}", directory=f"/wt-{pid}")

    def _recibo(self, pid, **extra):
        data = dict(self._entry(pid), status="delivered", commit="c" * 40)
        data.update(extra)
        inbox.write_request(str(dw_nucleo.receipt(self.root, pid)), data)
        return data

    @contextlib.contextmanager
    def _sin_candado(self):
        with patch.object(inbox, "launch_lock") as mock:
            mock.return_value = contextlib.nullcontext()
            yield

    def test_integrar_con_pr_registrado_se_bloquea_y_no_muta(self):
        a = self._entry("T-1--PM-test--001")
        self._recibo(a["id"])
        self._recibo("T-2--PM-test--002", pr=7, pr_head="h" * 40)
        antes = Path(dw_nucleo.receipt(self.root, a["id"])).read_bytes()
        with self._sin_candado(), \
                patch.object(dw_lineas, "_entry", return_value=a), \
                patch.object(dw_lineas, "_idle", return_value=None):
            with self.assertRaisesRegex(ValueError, r"congelada.*#7"):
                dw_lineas.integrate(self.root, a["id"], "db")
        self.assertEqual(Path(dw_nucleo.receipt(self.root, a["id"])).read_bytes(), antes)

    def _tablero(self, estado):
        os.makedirs(os.path.join(self.gestion, "epic-x"), exist_ok=True)
        Path(self.gestion, "epic-x", "STATUS.md").write_text(
            "| Ticket | Linea | PR | State | Notas |\n|---|---|---|---|---|\n"
            f"| T-1 x | n | — | {estado} 2026-11-21 | — |\n")

    def test_correccion_de_ticket_devuelto_no_la_frena_el_congelamiento(self):
        # 2026-11-21: la R3 de TABLERO no entraba porque la PR 175, que la
        # devolvió, congelaba la línea.
        self._tablero("returned")
        self.assertTrue(dw_lineas._corrige_devuelto(self._entry("T-1--PM-test--2")))
        self._tablero("reported")
        self.assertFalse(dw_lineas._corrige_devuelto(self._entry("T-1--PM-test--2")))

    def test_sin_fila_en_tablero_el_congelamiento_sigue(self):
        self.assertFalse(dw_lineas._corrige_devuelto(self._entry("T-1--PM-test--2")))

    def test_integrar_sin_pr_registrado_sigue_integrando(self):
        a = self._entry("T-1--PM-test--001")
        self._recibo(a["id"])
        self._recibo("T-2--PM-test--002")
        with self._sin_candado(), \
                patch.object(dw_lineas, "_entry", return_value=a), \
                patch.object(dw_lineas, "_idle", return_value=None), \
                patch.object(dw_lineas, "git", return_value="f" * 40), \
                patch.object(dw_nucleo, "git", return_value="f" * 40), \
                patch.object(dw_lineas, "_integrar_en_linea", return_value={"head": "f" * 40}):
            data = dw_lineas.integrate(self.root, a["id"], "db")
        self.assertEqual(data["linea_integrada"], "f" * 40)

    def test_aviso_de_linea_lista_cada_pedido(self):
        e1 = self._entry("T-1--PM-test--001")
        e2 = self._entry("T-2--PM-test--002")
        self._recibo(e1["id"], linea_integrada="h" * 40)
        self._recibo(e2["id"], linea_integrada="h" * 40)
        data = {"pr_repo": "owner/app", "pr": 9, "pr_head": "h" * 40}
        vistos = {}

        def _send(r, t, s, x):
            vistos["texto"] = x
            return "mid-1"

        with patch.object(pr_watch, "_already_delivered", return_value=False), \
                patch.object(inbox, "send", side_effect=_send):
            mid = dw_registro._avisar_pr_al_po(self.root, e1, data)
        self.assertEqual(mid, "mid-1")
        self.assertIn(e1["id"], vistos["texto"])
        self.assertIn(e2["id"], vistos["texto"])
        self.assertIn("pedidos", vistos["texto"])

    def test_aviso_sin_linea_sigue_nombrando_un_pedido(self):
        e = self._entry("T-1--PM-test--001")
        del e["linea"]
        data = {"pr_repo": "owner/app", "pr": 9, "pr_head": "h" * 40}
        vistos = {}

        def _send(r, t, s, x):
            vistos["texto"] = x
            return "mid-1"

        with patch.object(pr_watch, "_already_delivered", return_value=False), \
                patch.object(inbox, "send", side_effect=_send):
            dw_registro._avisar_pr_al_po(self.root, e, data)
        self.assertIn(f"(pedido {e['id']},", vistos["texto"])


if __name__ == "__main__":
    unittest.main()
