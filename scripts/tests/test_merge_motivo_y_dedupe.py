"""MERGE-MOTIVO-Y-DEDUPE · la firma que no mergea dice qué falta; un merge vivo por PR.

Todo con dobles (protocolo-tests M-49): sin git, gh, red ni reloj.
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
from worktree import merge_precheck as merge_previo  # noqa: E402
import gate.queue as gate_cola  # noqa: E402
import worktree_fixture  # noqa: E402
from unit.cli.test_merge_en_cola import PID, PR, Base  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


class _Montaje(Base):
    def setUp(self):
        super().setUp()
        # El precheck (MERGE-PRECHECK-FUERA-DE-FILA) tiene sus candados aparte:
        # aquí se prueba la cola, con pedidos que ya cumplen.
        parche = patch.object(merge_previo, "prechequear", return_value=None)
        parche.start()
        self.addCleanup(parche.stop)

    def _devuelve(self, motivo):
        ruta = self.root / ".lanzar" / f"{PID}.delivery"
        datos = json.loads(ruta.read_text(encoding="utf-8"))
        datos["revision"] = {"veredicto": "devuelve", "commit": self.sha,
                             "por": "PM-x", "motivo": motivo,
                             "fecha": "2026-11-30T00:00:00+00:00"}
        ruta.write_text(json.dumps(datos), encoding="utf-8")

    def _auto(self, pr=PR, head=None):
        return aprobaciones.encolar_merge(
            self.entry, root=str(self.root), candados_ok=None, head=head or self.sha,
            pr=pr, request_id=PID)

    def _manual(self):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": "claude"}), \
             patch.object(dw_cierre, "_entry", return_value=self.entry), \
             patch.object(dw_cierre, "_pedidos_de_pr", return_value=[PID]):
            return aprobaciones._mergear_encolado(str(self.root), None, PR, None)

    def _vivos(self, pr=PR):
        return [p for p in self._pedidos()
                if p.get("pr") == pr and p["estado"] in gate_cola.VIVOS]


@integracion
@lento("repo git temporal: la cola y la firma leen el head real")
class MotivoTest(_Montaje):
    def test_firma_con_devuelve_vigente_dice_el_motivo(self):
        self._devuelve("faltó evidencia")
        fila = self._firmar("claude")
        self.assertEqual(fila["merge_auto"]["estado"], "merge-pendiente")
        self.assertIn(f"el PM devolvió el pedido {PID}: faltó evidencia",
                      fila["merge_auto"]["aviso"])
        self.assertIn(PID, fila["merge_auto"]["aviso"])
        self.assertEqual(self._pedidos(), [])
        worktree_fixture.revisar_ok(self.root, PID, self.sha)
        self.assertEqual(aprobaciones.merge_si_cumple(
            str(self.root), PR, self.sha)["estado"], "merge-encolado")
        self.assertEqual(len(self._vivos()), 1)

    def test_con_la_revision_el_merge_se_encola_al_firmar(self):
        fila = self._firmar("claude")
        self.assertEqual(fila["merge_auto"]["estado"], "merge-encolado")
        self.assertNotIn("aviso", fila["merge_auto"])

    def test_sin_pedidos_no_hay_resultado(self):
        self.assertIsNone(aprobaciones.merge_si_cumple(str(self.root), PR + 1, self.sha))


@integracion
@lento("repo git temporal: la cola y la firma leen el head real")
class DedupeTest(_Montaje):
    def test_mergear_manual_no_duplica_merge_vivo_de_la_pr(self):
        auto = self._auto()
        self.assertEqual(self._manual()["gate_pedido"], auto["gate_pedido"])
        self.assertEqual(len(self._vivos()), 1)

    def test_manual_primero_y_automatico_despues_no_duplica(self):
        manual = self._manual()
        self.assertEqual(self._auto()["gate_pedido"], manual["gate_pedido"])
        self.assertEqual(len(self._vivos()), 1)

    def test_mergear_manual_de_dos_pr_no_colisiona(self):
        primero = self._auto(pr=PR)
        segundo = self._auto(pr=PR + 1)
        self.assertNotEqual(primero["gate_pedido"], segundo["gate_pedido"])
        self.assertEqual(sorted(p["pr"] for p in self._pedidos()), [PR, PR + 1])

    def test_merge_terminado_se_puede_reintentar(self):
        for terminal in ("rojo", "ok", "error", "interrumpido"):
            anterior = self._auto()
            gate_cola._terminar(str(self.gestion), anterior["gate_pedido"], terminal)
            nuevo = self._auto()
            self.assertNotEqual(nuevo["gate_pedido"], anterior["gate_pedido"])
            self.assertEqual(self._vivos()[0]["id"], nuevo["gate_pedido"])
            gate_cola._terminar(str(self.gestion), nuevo["gate_pedido"], "ok")

    def test_regate_entra_con_el_merge_corriendo(self):
        corriendo = self._auto()
        pedidos = gate_cola._leer(str(self.gestion))
        pedidos[0]["estado"] = "corriendo"
        gate_cola._escribir(str(self.gestion), pedidos)
        regate = gate_cola.encolar(
            str(self.project), sha="c" * 40, tipo="merge", pr=PR, etapa="regate",
            head=self.sha, root=str(self.root), origen={"request_id": PID, "pr": PR})
        self.assertNotEqual(regate["id"], corriendo["gate_pedido"])
        self.assertEqual(regate["etapa"], "regate")

    def test_misma_pr_en_dos_proyectos_no_colisiona(self):
        otro = self.project.parent / "otro"
        otro.mkdir()
        config_local(otro).write_text(
            config_local(self.project).read_text(encoding="utf-8"), encoding="utf-8")
        uno = gate_cola.encolar(str(self.project), sha=None, tipo="merge", pr=7, etapa="merge")
        dos = gate_cola.encolar(str(otro), sha=None, tipo="merge", pr=7, etapa="merge")
        self.assertNotEqual(uno["id"], dos["id"])

    def test_entrega_sigue_por_sha(self):
        s = str(self.project)
        uno = gate_cola.encolar(s, sha="d" * 40, tipo="entrega", pr=PR, etapa=None)
        igual = gate_cola.encolar(s, sha="d" * 40, tipo="entrega", pr=PR, etapa=None)
        otro = gate_cola.encolar(s, sha="e" * 40, tipo="entrega", pr=PR, etapa=None)
        self.assertEqual(uno["id"], igual["id"])
        self.assertNotEqual(uno["id"], otro["id"])

    def test_candados_ok_explicito_no_se_traga_por_un_pedido_sin_ellos(self):
        self._auto()
        pide = gate_cola.encolar(
            str(self.project), sha=None, tipo="merge", pr=PR, etapa="merge",
            head=None, candados_ok="motivo", sin_rojo=None, root=str(self.root),
            origen={"request_id": PID, "pr": PR})
        self.assertEqual(len(self._vivos()), 2)
        self.assertEqual(pide["candados_ok"], "motivo")


if __name__ == "__main__":
    unittest.main()
