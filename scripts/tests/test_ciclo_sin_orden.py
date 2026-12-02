"""Candado R5: `vigilar.ciclo` existe al importar barrido/vigilar en ambos órdenes."""
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent)]
from integracion import integracion  # noqa: E402
from worktree_fixture import importar_aislado, lento  # noqa: E402

SONDA = "import sweep.watch as vigilar\nassert callable(vigilar.ciclo), 'vigilar.ciclo ausente'\n"  # puente retirado: el destino


@integracion
@lento("dos hijos python: importa barrido/vigilar en ambos órdenes")
class CicloSinOrden(unittest.TestCase):
    def test_ambos_ordenes(self):
        for orden in (["sweep.sweep", "sweep.watch"], ["sweep.watch", "sweep.sweep"]):  # barrido y vigilar por su destino
            with self.subTest(orden=orden):
                self.assertEqual(importar_aislado(orden, {"sonda_ciclo": SONDA}), {})
