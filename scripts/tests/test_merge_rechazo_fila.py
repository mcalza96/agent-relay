"""MERGE-RECHAZO-FILA · cada rechazo de `mergear` deja fila con su motivo.

Rojo sin el fix: un `mergear` rechazado por sin-gate no dejaba ninguna fila.
Con el fix deja una `etapa="mergear"`, `resultado="rechazo"`, `motivo="sin-gate"`
y `observa` cuenta los rechazos en 14/24 en vez de decir CIEGO.

Todo con dobles: ni git, ni gh, ni suites reales. Lo real es `mergear`, el
escritor de `gates.jsonl` y `observa`.
"""
import contextlib
import json
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import cierre as dw_cierre  # noqa: E402
import observa  # noqa: E402

PEDIDO = "RECHAZO--PM-x--20261124213400-1"
PR = 7
SHA = "a" * 40


class MergeRechazoFilaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = base / "buzon"
        (self.root / ".lanzar").mkdir(parents=True)
        self.project = base / "app"
        self.project.mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n', encoding="utf-8")
        self.recibo = self.root / ".lanzar" / (PEDIDO + ".delivery")
        self.recibo.write_text(json.dumps({"id": PEDIDO, "pr": PR,
                                           "pr_head": SHA, "status": "delivered"}),
                               encoding="utf-8")

    def _filas(self):
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        if not ruta.is_file():
            return []
        return [json.loads(linea) for linea in ruta.read_text(encoding="utf-8").splitlines()]

    def _mergear_rechaza(self, mensaje):
        """Llama `mergear` con el merge ya rechazado por el mensaje dado."""
        parches = [
            patch.object(dw_cierre, "_entry", return_value={
                "id": PEDIDO, "project": str(self.project),
                "pm": "PM-x", "ticket": "T-1"}),
            patch.object(dw_cierre, "receipt", return_value=self.recibo),
            patch.object(dw_cierre.pr_mergeada, "_puerta_mergear", return_value=None),
            patch.object(dw_cierre, "_registrar_candados_ok", return_value=None),
            patch.object(dw_cierre, "_merge_pr", side_effect=ValueError(mensaje)),
        ]
        with contextlib.ExitStack() as pila:
            for parche in parches:
                pila.enter_context(parche)
            with self.assertRaisesRegex(ValueError, re.escape(mensaje)):
                dw_cierre.mergear(str(self.root), PEDIDO, None, ":memory:")

    def test_rechazo_sin_gate_deja_fila(self):
        mensaje = ("re-registra: main avanzó; el head registrado ya no contiene "
                   "origin/main (sin-gate: sin gate registrado para este head); no se mergeó")
        self._mergear_rechaza(mensaje)
        rechazos = [f for f in self._filas() if f.get("etapa") == "mergear"]
        self.assertEqual(len(rechazos), 1)
        fila = rechazos[0]
        self.assertEqual(fila["resultado"], "rechazo")
        self.assertEqual(fila["motivo"], "sin-gate")
        self.assertEqual((fila["pr"], fila["sha"]), (PR, SHA))
        self.assertEqual(fila["detalle"], mensaje)

    def test_rechazo_candados_deja_fila(self):
        mensaje = "candados: el PR borra aserciones sin justificación; no se mergeó"
        self._mergear_rechaza(mensaje)
        rechazos = [f for f in self._filas() if f.get("etapa") == "mergear"]
        self.assertEqual(len(rechazos), 1)
        self.assertEqual(rechazos[0]["motivo"], "candados")

    def test_observa_cuenta_rechazos_en_14_y_24(self):
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        filas = [
            {"inicio": "2026-11-24T21:00:00-03:00", "proyecto": "app", "pr": PR,
             "sha": SHA, "etapa": "mergear", "resultado": "rechazo",
             "motivo": "sin-gate", "detalle": "sin gate registrado para este head"},
            {"inicio": "2026-11-24T21:01:00-03:00", "proyecto": "app", "pr": PR + 1,
             "sha": "b" * 40, "etapa": "mergear", "resultado": "rechazo",
             "motivo": "candados", "detalle": "borra asserts"},
        ]
        ruta.write_text("\n".join(json.dumps(f) for f in filas) + "\n", encoding="utf-8")
        salida = observa.observa(str(self.gestion))
        linea14 = next(l for l in salida.splitlines() if l.startswith("14 candados-neto:"))
        linea24 = next(l for l in salida.splitlines() if l.startswith("24 head-exacto:"))
        self.assertNotIn("CIEGO", linea14)
        self.assertNotIn("CIEGO", linea24)
        self.assertIn("candados=1 de 2", linea14)
        self.assertIn("sin-gate=1 de 2", linea24)
        snap = observa.indicadores(str(self.gestion))
        self.assertEqual(snap["candados_neto"]["valor"], 1)
        self.assertEqual(snap["head_exacto"]["valor"], 1)
        self.assertFalse(snap["candados_neto"]["ciego"])
        self.assertFalse(snap["head_exacto"]["ciego"])


if __name__ == "__main__":
    unittest.main()
