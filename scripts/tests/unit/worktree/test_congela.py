"""Candados T-CONGELA: el aviso «PR listo» de `registrar-pr` lista TODOS los pedidos de la línea.

E4: anuncio parcial con la línea de 4 tickets. El rechazo de `integrar` con la
línea congelada vive en Rust desde RUST-90-ESTADO
(relay-request::integrar_reglas::congelada y corrige_devuelto).

Todo con dobles salvo el worktree de la línea, que sale de `worktree_fixture`
(por eso la clase es `@integracion`): `inbox.send` y
`pr_watch._already_delivered` son falsos; real es `_avisar_pr_al_po`.
"""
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
