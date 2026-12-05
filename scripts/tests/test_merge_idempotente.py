"""MERGE-IDEMPOTENTE · pedir dos veces el merge de una PR no deja un rojo falso.

Todo con dobles (protocolo-tests M-49): ni git, gh ni suites reales.
"""
import json
import os
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from worktree import approvals as aprobaciones  # noqa: E402
from worktree import close as dw_cierre  # noqa: E402
from worktree import merged_pr as dw_pr_mergeada  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
from unit.cli.test_merge_en_cola import PID, PR, Base  # noqa: E402

OID = "e" * 40  # a real merge oid is hex (RUST-63 validates it)
LINEA = "L1"


class _Montaje(Base):
    def setUp(self):
        super().setUp()
        self.vista = {"state": "MERGED", "mergeCommit": {"oid": OID},
                      "headRefOid": self.sha}
        self.ancestro = True
        self.avisos = []
        for parche in (
                patch.object(dw_pr_mergeada, "ya_mergeada", side_effect=self._doble_ya),
                patch.object(dw_cierre, "git", return_value="o" * 40),
                patch.object(dw_cierre, "_ancestor", side_effect=lambda *a: self.ancestro),
                patch.object(gate_cola, "_avisar",
                             side_effect=lambda *a, **k: self.avisos.append(a))):
            parche.start()
            self.addCleanup(parche.stop)

    def _doble_ya(self, project, number, heads):
        if isinstance(self.vista, Exception):
            return None
        v = dict(self.vista)
        if v.get("state") != "MERGED":
            return None
        if v.get("headRefOid") not in {h for h in heads if isinstance(h, str) and h}:
            return None
        if not self.ancestro:
            return None
        return (v.get("mergeCommit") or {}).get("oid") or None

    def _linea_cerrada(self):
        """Recibo de la línea ya cerrado: el primer merge entró."""
        ruta = self.root / ".lanzar" / f"{PID}.delivery"
        datos = json.loads(ruta.read_text(encoding="utf-8"))
        datos.update(status="closed", linea=LINEA)
        ruta.write_text(json.dumps(datos), encoding="utf-8")

    def _pedido_linea(self, head=None):
        return gate_cola.encolar(
            str(self.project), sha=head, tipo="merge", pr=PR, etapa="merge",
            root=str(self.root), db_path="", candados_ok=None, merge_auto=False,
            head=head, origen={"linea": LINEA, "pr": PR})


class IdempotenteTest(_Montaje):
    def test_segundo_merge_de_linea_ya_mergeada_termina_ok(self):
        self._linea_cerrada()
        estado, detalle = gate_cola._ejecutar_merge(self._pedido_linea())
        self.assertEqual(estado, "ok")
        self.assertIn(f"PR #{PR} ya mergeada ({OID[:12]})", detalle)
        self.assertEqual(self.avisos, [])

    def test_linea_sin_pedidos_y_pr_abierta_sigue_rojo(self):
        self._linea_cerrada()
        self.vista["state"] = "OPEN"
        estado, detalle = gate_cola._ejecutar_merge(self._pedido_linea())
        self.assertEqual(estado, "rojo")
        self.assertIn("ya no tiene pedidos", detalle)
        self.assertEqual(len(self.avisos), 1)

    def test_pr_mergeada_con_otro_head_sigue_rojo(self):
        self._linea_cerrada()
        self.vista["headRefOid"] = "z" * 40
        self.assertEqual(gate_cola._ejecutar_merge(self._pedido_linea())[0], "rojo")

    def test_sin_red_sigue_rojo(self):
        self._linea_cerrada()
        self.vista = OSError("sin red")
        self.assertEqual(gate_cola._ejecutar_merge(self._pedido_linea())[0], "rojo")

    def test_head_ajeno_al_main_sigue_rojo(self):
        self._linea_cerrada()
        self.ancestro = False
        self.assertEqual(gate_cola._ejecutar_merge(self._pedido_linea())[0], "rojo")

    def test_sin_heads_conocidos_no_verifica(self):
        self.assertIsNone(dw_pr_mergeada.ya_mergeada(str(self.project), PR, [None, ""]))

    def test_head_del_pedido_manda_sobre_los_recibos(self):
        self._linea_cerrada()
        estado, _ = gate_cola._ejecutar_merge(self._pedido_linea(head=self.sha))
        self.assertEqual(estado, "ok")
        self.vista["headRefOid"] = "z" * 40
        otro = self._pedido_linea(head="y" * 40)
        self.assertEqual(gate_cola._ejecutar_merge(otro)[0], "rojo")

    def test_atajo_usa_la_misma_primitiva(self):
        with patch.object(dw_pr_mergeada, "ya_mergeada", return_value=OID) as primitiva:
            self.assertEqual(dw_pr_mergeada._atajo_pr_mergeada(
                str(self.project), {"pr_head": self.sha}, PR), OID)
        primitiva.assert_called_once_with(str(self.project), PR, [self.sha])


class DedupeTest(_Montaje):
    def _auto(self):
        return aprobaciones.encolar_merge(
            self.entry, root=str(self.root), candados_ok=None, head=self.sha,
            pr=PR, request_id=PID)

    def _manual(self):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "claude"}), \
             patch.object(dw_cierre, "_entry", return_value=self.entry), \
             patch.object(dw_cierre, "_pedidos_de_pr", return_value=[PID]):
            return aprobaciones._mergear_encolado(str(self.root), None, PR, None)

    def test_aprobar_auto_y_mergear_cli_dejan_un_solo_pedido(self):
        auto = self._auto()
        manual = self._manual()
        self.assertEqual(len(self._pedidos()), 1)
        self.assertEqual(auto["gate_pedido"], manual["gate_pedido"])
        self.assertEqual(manual["estado"], "merge-encolado")

    def test_segundo_pedido_con_otro_head_si_se_encola(self):
        self._auto()
        gate_cola.encolar(str(self.project), sha="b" * 40, tipo="merge", pr=PR,
                          etapa="merge", head="b" * 40, root=str(self.root),
                          origen={"request_id": PID, "pr": PR})
        self.assertEqual(len(self._pedidos()), 2)

    def test_flujo_doble_sin_fila_roja(self):
        llamadas = []

        def mergear(root, request_id, pr, **kw):
            llamadas.append(pr)
            ruta = self.root / ".lanzar" / f"{PID}.delivery"
            datos = json.loads(ruta.read_text(encoding="utf-8"))
            datos["status"] = "closed"
            ruta.write_text(json.dumps(datos), encoding="utf-8")
            return {"status": "closed"}

        self._auto()
        self._manual()
        with patch.object(dw_cierre, "mergear", side_effect=mergear):
            while gate_cola.avanzar(str(self.gestion)):
                pass
        filas = self._pedidos()
        self.assertEqual([f["estado"] for f in filas], ["ok"])
        self.assertEqual(llamadas, [PR])


if __name__ == "__main__":
    unittest.main()
