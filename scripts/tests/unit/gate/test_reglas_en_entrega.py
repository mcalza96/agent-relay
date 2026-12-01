#!/usr/bin/env python3
"""Doble de un test de regla roto: el rechazo dice por qué y cómo arreglarlo.

Fase 1: el núcleo arma el mensaje; `entregar` NO se toca (fase 2 congelada).
El doble sustituye la corrida del test por un id y un detalle, y comprueba el
formato sin lanzar procesos ni encolar nada.
"""
import unittest

from core import paths
from core import receipt_contract as contrato

REPO = str(paths.REPO)


class ReglasEnEntregaTest(unittest.TestCase):
    def test_doble_regla_rota_rechaza_con_por_que_y_arreglo(self):
        regla = contrato.reglas(REPO)["T1"]
        rechazo = contrato.rechazo_regla(
            REPO, "T1", "scripts/tests/test_nuevo.py:NuevoTest.test_git")
        self.assertTrue(rechazo.startswith("REGLA T1: "), rechazo)
        self.assertIn(" · por qué: " + regla["porque"], rechazo)
        self.assertIn(" · arreglo: " + regla["arreglo"], rechazo)
        self.assertIn("worktree_fixture() de scripts/tests/worktree_fixture.py", rechazo)

    def test_doble_con_id_no_registrado_no_produce_mensaje(self):
        with self.assertRaises(ValueError) as salida:
            contrato.rechazo_regla(REPO, "test_inexistente", "fallo del doble")
        self.assertIn("fuera del registro", str(salida.exception))


if __name__ == "__main__":
    unittest.main()
