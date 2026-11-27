"""Candado LINEA-PEDIDOS-VIVOS (decisión del dueño 2026-11-26 09:3x):
«mergear respeta pedidos vivos» (se descarta que `entregar` reabra la línea).

Escenario de la incidencia M-704: un pedido se lanza en la línea, se mergea la
PR de la línea y después el dev entrega ese pedido. Rojo sin el fix: `mergear`
cierra la línea entera y `entregar` rechaza con «la línea ... está cerrada».
Verde con el fix: `mergear` cierra solo lo que la PR integró, deja la línea
abierta con el pedido vivo posterior al head, avisa al PM y la entrega entra.

Git y GitHub reales contra el fixture (no procesos): el merge lo hace el doble
de `gh pr merge` con `git merge --no-ff`, igual que en `test_dev_worktree.py`.
"""
import json
import os
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

from integracion import salta_en_rapido

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from dw import cierre as dw_cierre, entrega as dw_entrega, lineas as dw_lineas, nucleo as dw_nucleo  # noqa: E402
import inbox  # noqa: E402


@lento('merge de línea con git y worktrees reales: el cierre depende del head de la PR')
@salta_en_rapido
class LineaPedidosVivosTest(DevWorktreeFixture, unittest.TestCase):
    def _escenario(self, con_vivo=True):
        """Línea urgencias con T-1 integrado en la PR y T-2 vivo lanzado después."""
        dw_lineas.open_line(str(self.root), "urgencias", "PM-test", str(self.project))
        e1 = self.launch("LECTURA-INICIAL--PM-test--001", linea="urgencias")
        dw_entrega.deliver(str(self.root), e1["id"], self.commit(e1, "inicial"), e1["directory"])
        dw_lineas.integrate(str(self.root), e1["id"], str(self.database))
        e2 = self.launch("LECTURA-ACOTADA--PM-test--002", linea="urgencias") if con_vivo else None
        head = self.git("rev-parse", "pm/urgencias")
        self.register_pr(e1, head, pr=1, branch="pm/urgencias", linea=True)
        from dw import preview as dw_preview
        dw_preview.register_preview(str(self.root), e1["id"], 1, None, None, None, None)
        return e1, e2, head

    def _escenario_con_sync(self, *, con_vivo=True):
        """PR registrada con head H, main avanza y la línea se sincroniza después.

        GitHub mergea H (por `--match-head-commit`), no la punta ya movida por el
        sync: es el caso de la incidencia, donde la punta queda fuera del merge.
        """
        dw_lineas.open_line(str(self.root), "urgencias", "PM-test", str(self.project))
        e1 = self.launch("LECTURA-INICIAL--PM-test--001", linea="urgencias")
        dw_entrega.deliver(str(self.root), e1["id"], self.commit(e1, "inicial"), e1["directory"])
        dw_lineas.integrate(str(self.root), e1["id"], str(self.database))
        head = self.git("rev-parse", "pm/urgencias")  # H: lo que registró la PR
        self.register_pr(e1, head, pr=1, branch="pm/urgencias", linea=True)
        from dw import preview as dw_preview
        dw_preview.register_preview(str(self.root), e1["id"], 1, None, None, None, None)
        (self.project / "avance.txt").write_text("avance en main\n")
        self.git("add", "avance.txt")
        self.git("commit", "-qm", "Avance en main")
        self.git("push", "-q", "origin", "main")
        if con_vivo:
            e2 = self.launch("LECTURA-ACOTADA--PM-test--002", linea="urgencias")
        else:
            dw_lineas.sync_line(str(self.root), "urgencias")
            e2 = None
        return e1, e2, head

    def _punta(self):
        return self.git("rev-parse", "pm/urgencias")

    def _exigir_api_pr_head(self):
        """Candado adaptado al contrato de main (M-783): `close_line` expone
        `pr_head` como parámetro público; main no trae el helper privado
        `_pr_head_de_linea`, así que no se importa. Los tests pasan el head
        por la API pública (`mergear(head=…)` / `close_line(pr_head=…)`).
        """
        self.assertIn("pr_head", dw_lineas.close_line.__kwdefaults__)

    def _fusionar_head_fuera(self, head):
        """Merge de la punta, fuera de `mergear` (vía manual del ticket).

        main exige que la punta esté contenida en `--integrado`, así que el
        merge se hace sobre la punta; `pr_head` se pasa aparte a `close_line`.
        """
        self.git("merge", "-q", "--no-ff", "-m", "Merge PR línea", "pm/urgencias")
        return self.git("rev-parse", "main")

    def _entregar_vivo(self, entry):
        """El dev termina el pedido vivo y lo entrega (git del fixture, fuera del test)."""
        (Path(entry["directory"]) / "acotada.txt").write_text("hecho por el dev\n")
        self.git("add", "acotada.txt", repo=entry["directory"])
        self.git("commit", "-qm", "Entrega del pedido vivo", repo=entry["directory"])
        sha = self.git("rev-parse", "HEAD", repo=entry["directory"])
        return dw_entrega.deliver(str(self.root), entry["id"], sha, entry["directory"]), sha

    def _mergear(self, head):
        merges = []

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                self.assertEqual(args[-3:], ("--merge", "--match-head-commit", head))
                self.git("merge", "-q", "--no-ff", "-m", "Merge PR línea", "pm/urgencias")
                merges.append(args)
                return ""
            return json.dumps({"state": "MERGED" if merges else "OPEN",
                               "mergeCommit": {"oid": self.git("rev-parse", "main")} if merges else None})

        self.gh_extra = gh_extra
        with patch.object(dw_cierre, "sync_main"):
            # main recibe `pr_head` por el kwarg público `head` de `mergear`.
            resultado = dw_cierre.mergear(str(self.root), None, 1, str(self.database), head=head)
        return resultado, merges

    def test_merge_no_cierra_linea_con_pedido_vivo_y_la_entrega_entra(self):
        e1, e2, head = self._escenario(con_vivo=True)
        resultado, merges = self._mergear(head)

        self.assertEqual(len(merges), 1)
        # Lo que la PR integró se cierra; el pedido vivo lanzado después, no.
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertEqual(resultado["vivos"], [e2["id"]])
        self.assertNotIn("closed", resultado)  # sin retiro físico de la línea
        registro = json.loads((self.root / ".lineas" / "urgencias.json").read_text())
        self.assertEqual(registro["vivos"], [e2["id"]])
        self.assertFalse(dw_nucleo.receipt(str(self.root), e2["id"]).exists())
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e1["id"]).read_text())["status"],
                         "closed")
        avisos = inbox.messages(str(self.root), "PM-test")
        self.assertTrue(any("queda abierta con pedidos vivos" in a.text for a in avisos), avisos)
        self.assertTrue(any("LECTURA-ACOTADA" in a.text for a in avisos), avisos)

        # El dev termina y entrega: con la línea abierta, la entrega entra.
        entrega, sha2 = self._entregar_vivo(e2)
        self.assertEqual(entrega["status"], "delivered")
        self.assertEqual(entrega["commit"], sha2)

    def test_merge_sin_pedidos_vivos_cierra_la_linea_como_antes(self):
        e1, e2, head = self._escenario(con_vivo=False)
        resultado, merges = self._mergear(head)

        self.assertEqual(len(merges), 1)
        self.assertIsNone(e2)
        self.assertIn("closed", resultado)
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertNotIn("vivos", resultado)
        registro = json.loads((self.root / ".lineas" / "urgencias.json").read_text())
        self.assertEqual(registro["closed"], resultado["closed"])
        self.assertFalse(Path(registro["directory"]).exists())

    def test_merge_usa_el_head_registrado_cuando_la_punta_avanzo_por_sync(self):
        self._exigir_api_pr_head()
        e1, e2, head = self._escenario_con_sync(con_vivo=True)
        self.assertNotEqual(self._punta(), head)
        resultado, merges = self._mergear(head)

        self.assertEqual(len(merges), 1)
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertEqual(resultado["vivos"], [e2["id"]])
        # main no escribe `status`: la línea abierta se comprueba por ausencia
        # de retiro y por la existencia del archivo de línea.
        self.assertNotIn("closed", resultado)
        self.assertTrue((self.root / ".lineas" / "urgencias.json").is_file())
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e1["id"]).read_text())["status"],
                         "closed")
        self.assertFalse(dw_nucleo.receipt(str(self.root), e2["id"]).exists())
        entrega, sha2 = self._entregar_vivo(e2)
        self.assertEqual((entrega["status"], entrega["commit"]), ("delivered", sha2))

    def test_cerrar_linea_con_pr_head_publico_respeta_vivos(self):
        self._exigir_api_pr_head()
        e1, e2, head = self._escenario_con_sync(con_vivo=True)
        merge = self._fusionar_head_fuera(head)
        # main no deriva el head del recibo: se pasa por la API pública.
        resultado = dw_lineas.close_line(str(self.root), "urgencias", merge, str(self.database),
                                         pr_head=head)

        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertEqual(resultado["vivos"], [e2["id"]])
        # main no escribe `status`: la línea abierta se comprueba por ausencia
        # de retiro y por la existencia del archivo de línea.
        self.assertNotIn("closed", resultado)
        self.assertTrue((self.root / ".lineas" / "urgencias.json").is_file())
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e1["id"]).read_text())["status"],
                         "closed")

    def test_cierre_con_punta_adelantada_solo_por_sync_no_pierde_trabajo(self):
        self._exigir_api_pr_head()
        e1, e2, head = self._escenario_con_sync(con_vivo=False)
        self.assertIsNone(e2)
        self.assertNotEqual(self._punta(), head)
        punta = self._punta()
        resultado, merges = self._mergear(head)

        self.assertEqual(len(merges), 1)
        # main retira la línea porque la punta ya está en el merge: el trabajo
        # no se pierde (la punta es ancestro de main), que es lo que aquí importa.
        self.assertEqual(resultado["cerrados"], [e1["id"]])
        self.assertNotIn("vivos", resultado)
        self.assertIn("closed", resultado)
        registro = json.loads((self.root / ".lineas" / "urgencias.json").read_text())
        self.assertEqual(registro["sha_final"], punta)  # el tip queda registrado: no se borra trabajo
        self.assertEqual(registro["closed"], resultado["closed"])
        self.assertFalse(Path(registro["directory"]).exists())


if __name__ == "__main__":
    unittest.main()
