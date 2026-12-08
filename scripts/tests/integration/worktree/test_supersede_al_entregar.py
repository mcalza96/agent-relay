"""SUPERSEDE-AL-ENTREGAR: un relanzamiento reemplaza a la entrega anterior cuando entrega.

Candados:
- lanzar no toca la entrega anterior ni los pedidos de su PR;
- entregar el relanzamiento marca la anterior `superseded` con `superseded_by`;
- descartar el relanzamiento sin entregar deja la anterior `delivered`.
"""
import json
import sys
import unittest
from pathlib import Path

from integracion import salta_en_rapido
import dw_fixture as fixtures  # noqa: E402
from worktree_fixture import lento  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import delivery as dw_entrega  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from worktree import register as dw_registro  # noqa: E402


@salta_en_rapido
@lento('worktrees y entregas reales del fixture con relanzamientos')
class SupersedeAlEntregarTest(fixtures.DevWorktreeFixture, unittest.TestCase):
    prefijo = fixtures.DevWorktreeFixture.prefijo
    prefijo_linea = fixtures.DevWorktreeFixture.prefijo_linea
    def abrir_linea(self, name="frontera"):
        return fixtures.abrir_linea(str(self.root), name, "PM-test", str(self.project))

    def entregar_en_linea(self, request, name="frontera"):
        entry = self.launch(request, linea=name)
        sha = self.commit(entry)
        dw_entrega.deliver(str(self.root), entry["id"], sha, entry["directory"])
        return entry, sha

    def _linea_con_entrega(self):
        """R8: entrega integrada en una línea con PR (el caso de la PR 328)."""
        _, first, _sha = self.prefijo_linea("frontera", integrar=False)
        fixtures.integrar_pedido(self.root, first["id"], self.database, self.project)
        self.register_pr(first, self.git("rev-parse", "pm/frontera"),
                         branch="pm/frontera", linea=True)
        return first

    def _relanzar(self):
        """R9: encolado con --retry y worktree preparado, como hace lanzar.py."""
        prompt = self.root.parent / "retry-prompt.md"
        prompt.write_text("TO: dev T-1\nrelanzamiento\n", encoding="utf-8")
        rid = inbox.lanzar(str(self.root), "PM-test", "T-1", str(prompt),
                           project=str(self.project), retry=True)
        entry = json.loads((self.root / ".lanzar" / f"{rid}.json").read_text())
        meta = dw_entrega.prepare(str(self.root), entry)
        session = "ses_" + rid
        entry.update(directory=meta["directory"], branch=meta["branch"],
                     base=meta["base"], gestion=meta["gestion"],
                     session=session, title="dev T-1",
                     ts="2026-11-24T21:00:00+00:00")
        self.harness_estado.estados[session] = "inactiva"
        with (self.root / ".lanzar" / "log").open("a") as f:
            f.write(json.dumps(entry) + "\n")
        return rid, entry

    def _recibo(self, request_id):
        return json.loads(dw_nucleo.receipt(str(self.root), request_id).read_text())

    def test_relanzar_deja_entrega_y_pedidos_de_la_pr(self):
        first = self._linea_con_entrega()
        pr = self._recibo(first["id"])["pr"]
        self._relanzar()
        self.assertEqual(self._recibo(first["id"])["status"], "delivered")
        self.assertEqual(dw_registro._pedidos_de_pr(str(self.root), pr), [first["id"]])

    def test_entregar_relanzamiento_supera_entrega_anterior(self):
        first = self._linea_con_entrega()
        rid, retry = self._relanzar()
        sha = self.commit(retry, "R9")
        dw_entrega.deliver(str(self.root), rid, sha, retry["directory"])
        anterior = self._recibo(first["id"])
        self.assertEqual((anterior["status"], anterior.get("superseded_by")),
                         ("superseded", rid))
        self.assertEqual(self._recibo(rid)["status"], "delivered")

    def test_descartar_relanzamiento_sin_entregar_no_toca_la_anterior(self):
        first = self._linea_con_entrega()
        pr = self._recibo(first["id"])["pr"]
        rid, retry = self._relanzar()
        # The reap already saw the session over: the native discard does not wait on it.
        (self.root / ".lanzar" / ".aviso-dev").write_text(retry["session"] + "\n")
        resultado = dw_cierre.descartar(str(self.root), rid, "R9 descartado sin entregar")
        self.assertEqual(resultado["status"], "descartado")
        anterior = self._recibo(first["id"])
        self.assertEqual((anterior["status"], anterior.get("superseded_by")),
                         ("delivered", None))
        self.assertEqual(dw_registro._pedidos_de_pr(str(self.root), pr), [first["id"]])


if __name__ == "__main__":
    unittest.main()
