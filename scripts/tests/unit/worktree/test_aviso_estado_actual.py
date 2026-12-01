"""AVISO-ESTADO-ACTUAL (D-26b): el aviso «revisa y mergea» no se emite sobre una
entrega que ya fue devuelta o cuyo ticket ya fue relanzado.

Rojo sin el fix: `_aviso_pr` devuelve el texto de espera de siempre y las
aserciones sobre el estado real fallan (no hay excepción ni error de import).
"""
import datetime
import json
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import tests  # noqa: E402,F401 — aísla el candado global y el turno de suite
from worktree import merged_pr as pr_mergeada  # noqa: E402

TICKET = "X-1"
PID = "X-1--PM-a--001"
PR = 7
COMMIT = "a" * 40


class AvisoEstadoActualTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "gestion" / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        self.datos = {"id": PID, "status": "delivered", "ticket": TICKET,
                      "project": str(self.root), "pr": PR, "commit": COMMIT}
        self.recibo = self.root / ".lanzar" / f"{PID}.delivery"
        self._escribir(self.recibo, self.datos, 25)

    def _escribir(self, path, datos, minutos):
        path.write_text(json.dumps(datos), encoding="utf-8")
        hace = time.time() - minutos * 60
        os.utime(path, (hace, hace))

    def _sello(self, minutos):
        return (datetime.datetime.now().astimezone()
                - datetime.timedelta(minutes=minutos)).strftime("%Y-%m-%d %H:%M %z")

    def aviso(self, datos=None):
        with patch.object(pr_mergeada, "_propuesta_mergeada", return_value=None):
            return pr_mergeada._aviso_pr(str(self.root), PID,
                                         datos or self.datos, TICKET, 25, {})

    def _sin_accion_falsa(self, texto):
        self.assertIn("esperando R", texto)
        self.assertNotIn("sin merge", texto)
        self.assertNotIn("revise y mergee", texto)

    def test_devuelta_vigente_no_pide_revisar_ni_mergear(self):
        datos = dict(self.datos, revision={"veredicto": "devuelve", "commit": COMMIT,
                                           "por": "PM-a", "fecha": "2026-11-30T15:25:00+00:00"})
        texto, etiqueta = self.aviso(datos)
        self._sin_accion_falsa(texto)
        self.assertEqual(etiqueta, f"PR #{PR}")

    def test_relanzamiento_encolado_no_pide_revisar_ni_mergear(self):
        pid = "X-1--PM-a--002"
        self._escribir(self.root / ".lanzar" / f"{pid}.delivery",
                       {"id": pid, "status": "encolado", "ticket": TICKET,
                        "created": self._sello(10)}, 10)
        texto, _ = self.aviso()
        self._sin_accion_falsa(texto)

    def test_relanzamiento_solo_en_log_no_pide_revisar_ni_mergear(self):
        pid = "X-1--PM-a--003"
        (self.root / ".lanzar" / "log").write_text(
            json.dumps({"id": pid, "ticket": TICKET, "status": "lanzado",
                        "ts": datetime.datetime.now().astimezone().isoformat()}) + "\n",
            encoding="utf-8")
        texto, _ = self.aviso()
        self._sin_accion_falsa(texto)

    def test_sin_devolucion_ni_relanzamiento_mantiene_el_aviso_de_siempre(self):
        texto, etiqueta = self.aviso()
        self.assertIn("sin merge", texto)
        self.assertIn("revise y mergee", texto)
        self.assertIn(TICKET, texto)
        self.assertEqual(etiqueta, f"PR #{PR}")


if __name__ == "__main__":
    unittest.main()
