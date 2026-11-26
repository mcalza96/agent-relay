#!/usr/bin/env python3
"""SEND-DESPIERTA: escribir en un buzón despierta al fondo ya, sin esperar su vuelta.

2026-11-26 (informe on demand, Opus): desde FONDO-UNICO el PM tardaba en
reaccionar mediana 3 min / p90 5 (antes 0 / 1): la marca la dejaba el watcher
del plugin y el fondo la veía en su próxima vuelta de launchd. `inbox.send` es
el chokepoint de todo mensaje: deja la marca que lee el fondo y lo arranca
(`proyectos.despertar_fondo`, el mismo de GATE-AL-ENCOLAR).

Candados:
1. Fuera de la suite, `send` deja la marca que `barrido.marcas_correo` lee y despierta al fondo.
2. Dentro de la suite no marca ni despierta.
"""
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import barrido  # noqa: E402
import gestion  # noqa: E402
import inbox  # noqa: E402
import proyectos  # noqa: E402


class SendDespiertaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name

    def enviar(self):
        with mock.patch.object(proyectos, "despertar_fondo") as fondo, \
             mock.patch.object(inbox.al_dueno, "asistente", return_value="claude"):
            inbox.send(self.root, "PM-a", "PO", "[encargo] lanza el siguiente")
        return fondo

    def test_send_marca_y_despierta_al_fondo(self):
        entorno = {k: v for k, v in os.environ.items() if k != gestion.TEST_REPO_ENV}
        with mock.patch.dict(os.environ, entorno, clear=True):
            fondo = self.enviar()
        fondo.assert_called_once_with()
        self.assertEqual(barrido.marcas_correo(self.root), ["PM-a"])

    def test_la_suite_no_marca_ni_despierta(self):
        with mock.patch.dict(os.environ, {gestion.TEST_REPO_ENV: "/repo"}):
            fondo = self.enviar()
        fondo.assert_not_called()
        self.assertEqual(barrido.marcas_correo(self.root), [])


if __name__ == "__main__":
    unittest.main()
