"""RECIBO-LANZADO-ENTREGA: el recibo nace al lanzar y la entrega lo completa.

Sin git ni harness: el recibo y la cola son archivos de una gestión temporal;
solo se doblan las lecturas de git de `completar`.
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

import worktree.engine as motor  # noqa: E402
from worktree import delivery as entrega; from worktree import state as nucleo; from worktree import transition as transicion  # noqa: E402

CANDADO_GLOBAL = True
SHA = "a" * 40
OTRO = "b" * 40


from binario_relay import asegurar_binario  # noqa: E402 -- RUST-02: compila una vez
asegurar_binario()
from integracion import integracion  # noqa: E402 -- el puente corre un binario real

@integracion
class ReciboLanzadoEntregaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="recibo-lanzado-")
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        self.gestion = base / "gestion"
        self.root = str(self.gestion / "inbox")
        (self.gestion / "inbox" / ".lanzar").mkdir(parents=True)
        (self.gestion / "inbox" / ".lineas").mkdir()
        (self.gestion / ".sesiones").mkdir()
        self.project = str(base / "proj")
        os.mkdir(self.project)
        entorno = mock.patch.dict(os.environ, {"SCRUM_GESTION": str(self.gestion)})
        entorno.start()
        self.addCleanup(entorno.stop)
        self.addCleanup(mock.patch.stopall)
        mock.patch.object(motor, "despertar").start()
        self.pid = "R-1"
        transicion.transicionar(self.root, self.pid, "encolado", project=self.project, ticket="T-1")
        transicion.transicionar(self.root, self.pid, "lanzado", session="ses-1", extra="del-lanzamiento")
        self.entry = {"id": self.pid, "project": self.project, "branch": "dev/T-1", "base": "0" * 40,
                      "gestion": str(self.gestion), "directory": str(base / "wt"), "session": "ses-1"}

    def recibo(self):
        return json.loads(nucleo.receipt(self.root, self.pid).read_text())

    def completar(self, sha=SHA):
        with mock.patch.object(entrega, "pedido_vivo", return_value=self.entry), \
                mock.patch.object(entrega, "_commit", return_value=sha), \
                mock.patch.object(entrega, "git", side_effect=lambda cwd, *a: sha if "rev-parse" in a else ""):
            return entrega.completar(self.root, self.pid, sha)

    def test_recibo_lanzado_sin_commit_se_completa_sin_perder_campos(self):
        self.assertIsNone(entrega._recibo_previo(self.root, self.pid, SHA))
        recibo = self.completar()
        self.assertEqual(recibo["status"], "delivered")
        self.assertEqual(recibo["commit"], SHA)
        self.assertEqual(recibo["extra"], "del-lanzamiento")
        self.assertEqual(self.recibo()["commit"], SHA)
        carpeta = nucleo.receipt(self.root, self.pid).parent
        self.assertEqual(len(list(carpeta.glob(self.pid + "*"))), 1)

    def test_commit_distinto_sigue_rechazandose(self):
        self.completar()
        with self.assertRaises(ValueError) as ctx:
            entrega._recibo_previo(self.root, self.pid, OTRO)
        self.assertIn("otro commit", str(ctx.exception))

    def test_reentrega_del_mismo_commit_es_idempotente(self):
        self.completar()
        self.assertEqual(entrega._recibo_previo(self.root, self.pid, SHA)["commit"], SHA)


if __name__ == "__main__":
    unittest.main()
