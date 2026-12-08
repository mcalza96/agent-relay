"""FLUJO-AVISOS-LANZADOR R4: a failed [listo] notice never silences delivery.

`completar` sends the notice before recording `delivered`: when the notice
fails, the error reaches stderr and the call raises, so no `delivered`
verdict exists for a notice that never landed. Git reads are doubles and the
notice failure is a double on `ruteo.enviar`; nothing touches the bridge.
"""
from __future__ import annotations

import contextlib
import io
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import messaging.routing as ruteo
import worktree.delivery as entrega
import worktree.state as nucleo

SHA = "a" * 40


class CompletarNoticeFailureTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = str(self.gestion / "inbox")
        (self.gestion / "inbox" / ".lanzar").mkdir(parents=True)
        (self.gestion / "inbox" / ".lineas").mkdir()
        (self.gestion / ".sesiones").mkdir()
        self.entry = {"id": "R-1", "project": str(base / "proj"),
                      "branch": "dev/T-1", "base": "0" * 40,
                      "gestion": str(self.gestion), "directory": str(base / "wt"),
                      "session": "ses-1", "ticket": "T-1"}

    def completar(self):
        with mock.patch.object(entrega, "pedido_vivo", return_value=self.entry), \
                mock.patch.object(entrega, "_commit", return_value=SHA), \
                mock.patch.object(entrega, "_recibo_previo", return_value=None), \
                mock.patch.object(entrega, "git",
                                  side_effect=lambda cwd, *a: SHA if "rev-parse" in a else ""):
            return entrega.completar(self.root, "R-1", SHA)

    def test_failed_notice_is_visible_and_nothing_is_delivered(self):
        with mock.patch.object(ruteo, "enviar",
                               side_effect=RuntimeError("bridge down")) as enviar, \
                mock.patch.object(entrega, "proyectar_recibo") as proyectar:
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                with self.assertRaises(ValueError) as ctx:
                    self.completar()
        enviar.assert_called_once()
        proyectar.assert_not_called()
        self.assertIn("[listo]", str(ctx.exception))
        self.assertIn("[listo]", stderr.getvalue())
        self.assertFalse(nucleo.receipt(self.root, "R-1").exists())


if __name__ == "__main__":
    unittest.main()
