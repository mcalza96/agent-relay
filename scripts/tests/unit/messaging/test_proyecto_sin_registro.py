#!/usr/bin/env python3
"""PROYECTO-SIN-REGISTRO: `check` avisa de gestión con correo sin registro.

Descubrimiento por `carga.jsonl` (el dato que el plugin ya escribe), sin lista
nueva. Rojo sin el fix: la gestión falsa con correo de hace 2 h aparece en
`check`. Registrada, pausada o sin correo no aparece. `check` no registra.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

import messaging.mailbox as inbox  # noqa: E402
import core.projects as proyectos  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

HOY = datetime.datetime.strptime("2026-11-25 14:00 -0300", inbox.FMT)


class SinRegistroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.raiz = self.tmp.name
        self.casa = os.path.join(self.raiz, "casa")
        os.makedirs(self.casa)
        parche = mock.patch.dict(os.environ, {"AGENT_RELAY_DIR": self.casa})
        parche.start()
        self.addCleanup(parche.stop)

    def _gestion(self, nombre, horas=2, correo=True, repo=None):
        gestion = os.path.join(self.raiz, nombre)
        root = os.path.join(gestion, "inbox")
        os.makedirs(os.path.join(gestion, ".sesiones"))
        os.makedirs(root)
        with open(os.path.join(gestion, ".sesiones", "carga.jsonl"), "w",
                  encoding="utf-8") as f:
            f.write(json.dumps({"ts": HOY.isoformat(), "buzon": root}) + "\n")
        if correo:
            when = (HOY - datetime.timedelta(hours=horas)).strftime(inbox.FMT)
            inbox.send(root, "PM-x", "PO", "[aviso] viejo", when)
        if repo is not None:
            os.makedirs(repo, exist_ok=True)
            with open(str(config_local(repo)), "w",
                      encoding="utf-8") as f:
                f.write(f'gestion = "{gestion}"\n')
        return gestion, root

    def _flags(self, root):
        return inbox.check(root, 8, today=HOY)

    def test_rojo_sin_fix_gestion_falsa_con_correo_viejo_aparece(self):
        repo = os.path.join(self.raiz, "repo-falsa")
        gestion, root = self._gestion("falsa", horas=2, repo=repo)
        flags = self._flags(root)
        self.assertEqual(len(flags), 1)
        self.assertIn("sin registro", flags[0])
        self.assertIn(gestion, flags[0])
        repo_real = os.path.realpath(repo)
        self.assertIn(f'repo = "{repo_real}"', flags[0])
        self.assertIn(f'gestion = "{gestion}"', flags[0])

    def test_registrada_no_aparece(self):
        repo = os.path.join(self.raiz, "repo-registrada")
        gestion, root = self._gestion("registrada", horas=2, repo=repo)
        proyectos.registrar(repo, gestion)
        self.assertEqual(self._flags(root), [])

    def test_pausada_no_aparece(self):
        repo = os.path.join(self.raiz, "repo-pausada")
        gestion, root = self._gestion("pausada", horas=2, repo=repo)
        with open(os.path.join(self.casa, "proyectos.toml"), "w",
                  encoding="utf-8") as f:
            f.write(f'[[pausado]]\ngestion = "{gestion}"\n')
        self.assertEqual(proyectos.pausados(), {os.path.abspath(gestion)})
        self.assertEqual(self._flags(root), [])

    def test_sin_correo_no_aparece(self):
        repo = os.path.join(self.raiz, "repo-sin-correo")
        _gestion, root = self._gestion("sin-correo", correo=False, repo=repo)
        self.assertEqual(self._flags(root), [])

    def test_correo_reciente_no_aparece(self):
        repo = os.path.join(self.raiz, "repo-reciente")
        _gestion, root = self._gestion("reciente", horas=0.1, repo=repo)
        self.assertLess(umbrales.LINEA_QUIETA_MIN, 60)
        self.assertEqual(self._flags(root), [])

    def test_check_no_registra_nada(self):
        repo = os.path.join(self.raiz, "repo-sin-registro")
        _gestion, root = self._gestion("sin-registro", horas=2, repo=repo)
        self.assertTrue(self._flags(root))
        self.assertFalse(os.path.exists(os.path.join(self.casa, "proyectos.toml")))


if __name__ == "__main__":
    unittest.main()
