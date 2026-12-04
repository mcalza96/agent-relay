"""PUENTE-DOBLE-UNITARIOS (M-2918): en unitarios el puente no lanza el binario real.

El doble común de `puente_doble` proyecta sin `subprocess`: encolar y
transicionar escriben el recibo igual con un `release` presente, ausente o
bogus (el guardia `[protocolo-tests]` falla el test si se lanza un proceso).
Sin binario utilizable falla igual que el puente real (RUST-22 R3).
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

RAIZ = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(RAIZ))

import messaging.mailbox as inbox  # noqa: E402
import worktree.engine as motor  # noqa: E402
from worktree import state as nucleo  # noqa: E402
from worktree import transition as transicion  # noqa: E402
from config_fixture import config_local  # noqa: E402
from core import rust_puente  # noqa: E402


class PuenteDobleTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="puente-doble-")
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / ".sesiones").mkdir()
        (self.root / "PM-test.md").write_text(inbox.HEADER.format(pm="PM-test"))
        self.project = base / "proj"
        self.project.mkdir()
        config_local(self.project).write_text('gestion = "gestion"\n')
        self.prompt = base / "prompt.md"
        self.prompt.write_text("TO: dev T-1\nhola\n")
        entorno = mock.patch.dict(os.environ, {"SCRUM_GESTION": str(self.gestion)})
        entorno.start()
        self.addCleanup(entorno.stop)
        despertar = mock.patch.object(motor, "despertar")
        despertar.start()
        self.addCleanup(despertar.stop)
        self.addCleanup(mock.patch.stopall)

    def test_unitario_no_lanza_el_binario_aunque_exista(self):
        # Rojo sin el fix: el puente real intentaría ejecutar esta ruta y
        # fallaría (o el guardia lo rechazaría por ser `release`). Con el
        # doble, encolar y transicionar escriben el recibo sin procesos.
        falso = Path("/no/existe/relay-falso")
        with mock.patch.object(rust_puente, "_binario", return_value=falso):
            pid = inbox.lanzar(str(self.root), "PM-test", "T-1",
                               str(self.prompt), project=str(self.project))
            transicion.transicionar(str(self.root), pid, "bloqueado")
        recibo = json.loads(nucleo.receipt(str(self.root), pid).read_text())
        self.assertEqual(recibo["status"], "bloqueado")

    def test_sin_binario_falla_como_el_real(self):
        with mock.patch.object(rust_puente, "_binario", return_value=None):
            with self.assertRaisesRegex(ValueError, "sin binario relay"):
                transicion.transicionar(str(self.root), "T-1--PM-test--001",
                                        "encolado", ticket="T-1")


if __name__ == "__main__":
    unittest.main()
