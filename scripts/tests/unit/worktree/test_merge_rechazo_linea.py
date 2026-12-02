"""MERGE-RECHAZO-LINEA · el rechazo de `mergear` deja fila también sin `entry`.

Hueco de MERGE-RECHAZO-FILA: `mergear` llamaba `_rechazo_merge` con
`locals().get("entry")`. En el camino de línea (`_mergear_linea`) y en
«PR sin pedido» ese nombre aún no existe, así que `_rechazo_merge` veía
`proyecto` vacío y salía sin escribir.

Candados: PR de línea rechazado deja fila con motivo y pr; lo mismo sin
pedido; el camino por pedido sigue igual. Todo con dobles: ni git, ni gh,
ni suites. Lo real es `mergear`, el escritor de `gates.jsonl` y la
resolución del proyecto.
"""
import contextlib
import io
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import close as dw_cierre  # noqa: E402
import core.projects as proyectos  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

PEDIDO = "RECHAZOLINEA--PM-x--20261124225111-1"
PR = 348
SHA = "a" * 40
LINEA = "linea-rechazo"


class MergeRechazoLineaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"  # `root` es el buzón, no su padre
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / ".sesiones").mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n', encoding="utf-8")
        self.recibo = self.root / ".lanzar" / (PEDIDO + ".delivery")

    def _entrega(self, **extra):
        datos = {"id": PEDIDO, "pr": PR, "pr_head": SHA,
                 "project": str(self.project), "linea": LINEA,
                 "rojo": {"head": SHA}, "status": "delivered"}
        datos.update(extra)
        self.recibo.write_text(json.dumps(datos), encoding="utf-8")

    def _filas(self):
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        if not ruta.is_file():
            return []
        return [json.loads(linea) for linea in ruta.read_text(encoding="utf-8").splitlines()]

    def _rechazos(self):
        return [f for f in self._filas() if f.get("etapa") == "mergear"]

    def _mergear_rechaza(self, mensaje, **kwargs):
        """`mergear` con el merge ya rechazado por `mensaje` (o antes del pedido)."""
        with patch.object(dw_cierre, "_entry", return_value={
                "id": PEDIDO, "project": str(self.project), "linea": LINEA,
                "pm": "PM-x", "ticket": "T-1"}), \
             patch.object(dw_cierre, "receipt", return_value=self.recibo), \
             patch.object(dw_cierre.pr_mergeada, "_puerta_mergear", return_value=None), \
             patch.object(dw_cierre, "_registrar_candados_ok", return_value=None), \
             patch.object(dw_cierre, "_merge_pr", side_effect=ValueError(mensaje)):
            with self.assertRaisesRegex(ValueError, re.escape(mensaje)):
                dw_cierre.mergear(str(self.root), kwargs.pop("pedido"), kwargs.pop("pr"),
                                  ":memory:", **kwargs)

    def test_linea_rechazada_deja_fila_con_motivo_y_pr(self):
        """Candado 1: PR de línea (sin `entry` en `mergear`) deja la fila."""
        self._entrega()
        mensaje = "candados: el PR borra aserciones sin justificación; no se mergeó"
        self._mergear_rechaza(mensaje, pedido=None, pr=PR, merge_auto=True, head=SHA)
        rechazos = self._rechazos()
        self.assertEqual(len(rechazos), 1)
        fila = rechazos[0]
        self.assertEqual(fila["resultado"], "rechazo")
        self.assertEqual(fila["motivo"], "candados")
        self.assertEqual((fila["pr"], fila["sha"]), (PR, SHA))
        self.assertEqual(fila["detalle"], mensaje)

    def test_sin_pedido_deja_fila_desde_el_repo_de_la_gestion(self):
        """Candado 2: «PR sin pedido» también deja fila."""
        mensaje = f"PR #{PR} sin pedido: no hay retoque propio; crea el pedido con un PM"
        registro = {str(self.project): {"repo": str(self.project),
                                        "gestion": str(self.gestion)}}
        with patch.object(proyectos, "leer", return_value=registro):
            self._mergear_rechaza(mensaje, pedido=None, pr=PR)
        rechazos = self._rechazos()
        self.assertEqual(len(rechazos), 1)
        fila = rechazos[0]
        self.assertEqual(fila["resultado"], "rechazo")
        self.assertEqual(fila["pr"], PR)
        self.assertEqual(fila["detalle"], mensaje)

    def test_camino_por_pedido_sigue_igual(self):
        """Candado 3: con `--pedido` la fila se escribe como siempre."""
        self._entrega()
        # MERGE-FUSION: `sin-gate` ya no rechaza (gatea la fusión); el camino
        # por pedido se cubre con otro rechazo real de `_RECHAZOS_MERGE`.
        mensaje = "cola: no hay turno disponible; no se mergeó"
        self._mergear_rechaza(mensaje, pedido=PEDIDO, pr=None)
        rechazos = self._rechazos()
        self.assertEqual(len(rechazos), 1)
        fila = rechazos[0]
        self.assertEqual(fila["resultado"], "rechazo")
        self.assertEqual(fila["motivo"], "cola")
        self.assertEqual((fila["pr"], fila["sha"]), (PR, SHA))

    def test_sin_proyecto_lo_dice_por_stderr(self):
        """Sin proyecto, avisa por stderr en vez de salir callado."""
        mensaje = f"PR #{PR} sin pedido: no hay retoque propio; crea el pedido con un PM"
        stderr = io.StringIO()
        with patch.object(proyectos, "leer", return_value={}), \
             contextlib.redirect_stderr(stderr):
            self._mergear_rechaza(mensaje, pedido=None, pr=PR)
        self.assertIn("sin proyecto", stderr.getvalue())
        self.assertEqual(self._filas(), [])


if __name__ == "__main__":
    unittest.main()
