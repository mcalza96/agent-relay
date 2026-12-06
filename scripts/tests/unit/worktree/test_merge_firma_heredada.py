"""Candados de MERGE-FIRMA-HEREDADA: una firma mergea si la PR ya cumple.

Opción (a) del dueño (M-3282): en `aprobar` basta `_cumple(...)` más la
guarda `_pedidos_de_pr` (entrega `delivered`); se borra `not ya_cumplia`.
"""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from worktree import approvals as aprobaciones; from gate import merge_row as fila_merge
import gate.queue as gate_cola
import gate.boundary as frontera  # noqa: E402 (RUST-41 R6: cupo/carril por el binario; aquí se dobla el seam)
import worktree_fixture
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CANDADO_GLOBAL = True
H0 = "a" * 40
H1 = "b" * 40


@integracion  # GATE-QUEUE-IO-NATIVE: the drainer claims through the real binary
@lento("the gate queue drainer runs the relay binary")
class MergeFirmaHeredadaTest(unittest.TestCase):
    def setUp(self):
        worktree_fixture.sin_precheck(self)
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.project = self.base / "app"
        self.project.mkdir()
        self.gestion = self.base / "gestion"
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\nmerge_autoriza = ["po", "tecnica"]\n')

    def tearDown(self):
        self.tmp.cleanup()

    def _fila(self, por, sha):
        path = self.gestion / ".sesiones/aprobaciones.jsonl"
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("a", encoding="utf-8") as f:
            f.write(json.dumps({"pr": 7, "sha": sha, "por": por}) + "\n")

    def _aprobar(self, buzon, sha, pedidos, worker=False):
        # El enqueue lee `id`/`ticket`/`pm` del lanzamiento, igual que en la
        # firma real: el doble viejo solo traía `project`.
        lanzamiento = {"id": "pedido-1", "project": str(self.project),
                       "ticket": "MERGE-FIRMA-HEREDADA", "pm": "PM-test"}
        root = self.base / "inbox"
        (root / ".lanzar").mkdir(parents=True, exist_ok=True)
        (root / ".lanzar" / "pedido-1.delivery").write_text(json.dumps(
            {"id": "pedido-1", "status": "delivered", "commit": sha,
             "pr_head": sha,
             "project": str(self.project), "gestion": str(self.gestion)}), encoding="utf-8")
        worktree_fixture.revisar_ok(root, "pedido-1", sha)
        # RUST-41 R6: `avanzar` sirve el cupo por `relay gate`; este candado
        # prueba la herencia de la firma, no la regla (Rust `carril.rs`).
        def _primero(pedidos, conc, carril, clave=None):
            ordenados = sorted((p for p in pedidos if p.get("estado") == "encolado"),
                               key=clave or (lambda p: p.get("seq", 0)))
            return ordenados[0] if ordenados else None
        with patch("inbox.launch_records", return_value=[lanzamiento]), \
                patch("gestion.raiz_gestion", return_value=str(self.gestion)), \
                patch.object(aprobaciones, "_ui_de_pr", return_value=True), \
                patch("worktree.register._pedidos_de_pr", return_value=pedidos), \
                patch("worktree.close.mergear") as mergear, \
                patch.object(gate_cola, "despertar", lambda g: None), \
                patch.object(gate_cola, "_despertar", lambda g: None), \
                patch.object(frontera, "cupo_carril", return_value=1), \
                patch.object(frontera, "reclamo_carril", side_effect=_primero), \
                patch.object(gate_cola, "_correr_hijo",
                             side_effect=lambda g, p: gate_cola._ejecutar(p)), \
                patch.dict(os.environ, {"AGENT_RELAY_BUZON": buzon}):
            fila = aprobaciones.aprobar(str(root), 7, sha)
            if worker:
                gate_cola.avanzar(str(self.gestion))
        return fila, mergear

    def test_firma_nueva_sobre_head_que_ya_cumplia_por_herencia_mergea(self):
        # H0 firma tecnica; H1 mismo árbol fusionado + po exacta: la política ya se
        # cumplía para H1 antes de la firma nueva (rojo sin el fix).
        self._fila("tecnica", H0)
        self._fila("po", H1)
        with patch.object(fila_merge, "misma_fusion", side_effect=lambda _p, a, b, main=None: True):
            fila, mergear = self._aprobar("claude", H1, ["pedido-1"], worker=True)
        # Antes `mergear` se llamaba en la firma; ahora lo llama el worker sobre
        # el pedido que la firma dejó en la cola.
        mergear.assert_called_once()
        self.assertEqual(mergear.call_args.kwargs.get("head"), H1)
        self.assertEqual(fila.get("merge_auto", {}).get("estado"), "merge-encolado")
        self.assertTrue(fila["merge_auto"].get("gate_pedido"))

    def test_firma_sobre_pr_sin_entrega_delivered_no_mergea(self):
        self._fila("tecnica", H0)
        self._fila("po", H1)
        with patch.object(fila_merge, "misma_fusion", side_effect=lambda _p, a, b, main=None: True):
            _, mergear = self._aprobar("claude", H1, [])
        mergear.assert_not_called()

    def test_firma_que_no_completa_la_politica_no_mergea(self):
        self._fila("po", H1)
        with patch.object(fila_merge, "misma_fusion", side_effect=lambda _p, a, b, main=None: a == b):
            _, mergear = self._aprobar("PO", H1, ["pedido-1"])
        mergear.assert_not_called()


if __name__ == "__main__":
    unittest.main()
