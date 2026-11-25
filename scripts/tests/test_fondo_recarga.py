#!/usr/bin/env python3
"""Candado FONDO-RECARGA: el fondo se re-ejecuta si la skill cambió.

Rojo sin el fix (D-26b): un fondo simulado que arranca en HEAD A y ve HEAD B
al comenzar la pasada sigue con el código cargado; no llama a `os.execv`. Con
el fix, re-ejecuta el proceso con los mismos argumentos antes de cualquier
trabajo. Con el mismo HEAD no se re-ejecuta.

Unitario: doble del git de la skill y de `os.execv`; sin procesos reales
(protocolo-tests M-49). `ReEjecutado` corta la pasada donde execv no volvería.
"""
import os
import sys
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)

import barrido  # noqa: E402
import barrido_lider  # noqa: E402
import install  # noqa: E402
import skill_al_dia  # noqa: E402

HEAD_A = "a" * 40
HEAD_B = "b" * 40
SKILL_FALSA = "/skill/falsa"


class ReEjecutado(Exception):
    """Señal local: en producción `os.execv` no vuelve; aquí corta la pasada."""


class FondoRecargaTest(unittest.TestCase):
    def _preparar(self, head, foto=HEAD_A):
        """Foto de arranque `foto`; el git de la skill responde `head`."""
        self.head = head
        self.git_llamadas = []
        self.execs = []

        def git(skill, *args):
            self.git_llamadas.append((str(skill), args))
            return self.head

        def execv(ruta, args):
            self.execs.append((ruta, args))
            raise ReEjecutado()

        parches = [
            mock.patch.object(barrido, "_HEAD_SKILL_ARRANQUE", foto, create=True),
            mock.patch.object(install, "skill_dir", return_value=Path(SKILL_FALSA)),
            mock.patch.object(skill_al_dia, "_corre", side_effect=git),
            mock.patch.object(barrido.os, "execv", side_effect=execv),
            mock.patch.object(barrido_lider, "soy_lider_fondo", return_value=False),
            mock.patch.object(sys, "argv", ["barrido.py", "--fondo"]),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def test_cambio_de_head_relanza_antes_de_hacer_trabajo(self):
        self._preparar(HEAD_B)
        with self.assertRaises(ReEjecutado):
            barrido.barrer_fondo()
        self.assertEqual(self.execs, [
            (sys.executable, [sys.executable, "barrido.py", "--fondo"])])
        self.assertEqual(self.git_llamadas, [
            (SKILL_FALSA, ("rev-parse", "HEAD"))])

    def test_mismo_head_no_relanza(self):
        self._preparar(HEAD_A)
        salidas = barrido.barrer_fondo()
        self.assertEqual(self.execs, [])
        self.assertTrue(any("no es líder" in s for s in salidas))

    def test_main_fija_la_foto_de_arranque(self):
        """La foto de arranque la toma el job, no se inventa en el test."""
        self._preparar(HEAD_A, foto=None)
        salidas = []
        with mock.patch("builtins.print", side_effect=salidas.append):
            barrido.main(["--fondo"])
        self.assertEqual(barrido._HEAD_SKILL_ARRANQUE, HEAD_A)
        self.assertEqual(self.execs, [])
        self.assertTrue(any("no es líder" in s for s in salidas))


if __name__ == "__main__":
    unittest.main()
