"""MERGEAR-PREVIEW-ANTES · mergear rechaza en el precheck el merge sin preview.

Sin encolar: el rechazo temprano solo aplica a PRs con UI (mismo criterio
que hoy decide si se exige preview: `aprobaciones._ui_de_pr`); sin UI, con
preview real o con `--sin-preview`, el flujo sigue igual.
"""
import unittest
from unittest.mock import patch

from worktree import approvals as aprobaciones
from worktree import pr_boundary as frontera_pr
from gate import runner as gate
from worktree import merged_pr as pr_mergeada
from worktree import register as registro
import messaging.routing as ruteo
from unit.cli.test_merge_en_cola import PID, PR, Base
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

CANDADO_GLOBAL = True
MAIN = "m" * 40


class _Pre(Base):
    """Todos los validadores en verde; cada test rompe solo el suyo."""

    def setUp(self):
        super().setUp()
        self._sin_precheck.stop()  # aquí el precheck es el real, con sus validadores doblados
        self.vista = {"state": "OPEN", "headRefOid": self.sha}
        self.dobles = {
            "vista": patch.object(pr_mergeada, "_vista_pr", side_effect=lambda p, n: self.vista),
            "firmas": patch.object(aprobaciones, "_motivo_pendiente", return_value=None),
            "git": patch.object(gate, "git", return_value=MAIN),
            "commit": patch.object(gate, "_commit", side_effect=lambda p, h: h),
            "ancestro": patch.object(gate, "_ancestor", return_value=False),
            "fusion": patch.object(gate, "_previa_fusion", return_value=(True, 0.0, [])),
            "candados": patch.object(gate, "_candados_borrados", return_value=None),
            "frontera": patch.object(frontera_pr, "_exigir_frontera", return_value=None),
            "arbol": patch.object(registro, "arbol_a_registrar", return_value=None),
        }
        self.d = {k: p.start() for k, p in self.dobles.items()}
        for p in self.dobles.values():
            self.addCleanup(p.stop)
        enviar = patch.object(ruteo, "enviar", return_value="M-1")
        self.enviar = enviar.start()
        self.addCleanup(enviar.stop)

    def _encolar(self, pr=PR, head=None, candados_ok=None, merge_auto=False,
                 linea=None, request_id=PID):
        if linea is None:
            return aprobaciones.encolar_merge(
                self.entry, root=str(self.root), candados_ok=candados_ok,
                head=head or self.sha, pr=pr, merge_auto=merge_auto,
                request_id=request_id)
        return aprobaciones.encolar_merge(
            self.entry, root=str(self.root), candados_ok=candados_ok,
            head=head or self.sha, pr=pr, merge_auto=merge_auto,
            linea=linea)


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class RechazaSinPreviewTest(_Pre):
    def test_con_ui_sin_preview_rechaza_sin_fila(self):
        # Recibo sin llave "preview": el criterio real dice que hay UI.
        self._receipt()  # preview="__ausente__": sin llave
        self.assertIs(aprobaciones._ui_de_pr(str(self.root), PR), True)
        res = self._encolar()
        self.assertEqual(res["estado"], "merge-rechazado")
        self.assertIn("preview", res["motivo"])
        self.assertEqual(self._pedidos(), [])  # la cola no ganó fila

    def test_con_ui_sin_preview_linea_menciona_la_linea(self):
        self._receipt()
        res = self._encolar(linea="L-test")
        self.assertEqual(res["estado"], "merge-rechazado")
        self.assertIn("L-test", res["motivo"])
        self.assertEqual(self._pedidos(), [])

    def test_sin_ui_sin_preview_se_encola_normal(self):
        self._receipt()
        with patch.object(aprobaciones, "_ui_de_pr", return_value=False):
            res = self._encolar()
        self.assertEqual(res["estado"], "merge-encolado")
        self.assertEqual(len(self._pedidos()), 1)


@integracion  # GATE-QUEUE-IO-NATIVE: the queue file is written by the relay binary
@lento("the gate queue file is written by the relay binary")
class EncolaConPreviewTest(_Pre):
    def test_con_sin_preview_se_encola(self):
        # `--sin-preview` deja la llave vacía: cuenta como registrado.
        self._receipt(preview=None)
        res = self._encolar()
        self.assertEqual(res["estado"], "merge-encolado")
        self.assertEqual(len(self._pedidos()), 1)

    def test_con_preview_real_se_encola(self):
        self._receipt(preview={"port": 3100, "sha": self.sha})
        res = self._encolar()
        self.assertEqual(res["estado"], "merge-encolado")
        self.assertEqual(len(self._pedidos()), 1)

    def test_merge_auto_no_exige_preview(self):
        # El worker solo exige preview al merge manual; el precheck igual.
        self._receipt()
        res = self._encolar(merge_auto=True)
        self.assertEqual(res["estado"], "merge-encolado")
        self.assertEqual(len(self._pedidos()), 1)


if __name__ == "__main__":
    unittest.main()
