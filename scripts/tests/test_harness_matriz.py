import os
import sys
import unittest

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
sys.path.insert(0, os.path.join(ROOT, "scripts"))
import harness


class HarnessMatrizTest(unittest.TestCase):
    def test_matriz_total_y_pendientes_con_ticket(self):
        adapters = os.path.join(ROOT, "adapters")
        self.assertEqual(harness.adaptadores(adapters),
                         ["claude", "codex", "falso", "opencode"])
        for nombre in harness.adaptadores(adapters):
            mod = harness.cargar(adapters, nombre)
            matriz = harness.validar_matriz(mod, nombre)
            self.assertEqual(set(matriz), set(harness.CONOCIDAS))
            self.assertTrue(all(v.get("ticket") for v in matriz.values()
                                if v["estado"] == "pendiente"))
        self.assertEqual(harness.cargar(adapters, "claude").CAPACIDADES[
            harness.INTERRUMPIR]["ticket"], "PARIDAD-CLAUDE")
        codex = harness.cargar(adapters, "codex").CAPACIDADES
        self.assertEqual(codex[harness.INTERRUMPIR]["ticket"], "PARIDAD-CODEX")
        self.assertEqual(codex[harness.GUARD]["ticket"], "GUARD-CODEX")

    def test_matriz_cli_lista_los_cuatro_adapters(self):
        texto = harness.matriz_texto(os.path.join(ROOT, "adapters"))
        self.assertIn("capacidad | claude | codex | falso | opencode", texto)
        self.assertIn("pendiente PARIDAD-CODEX", texto)


if __name__ == "__main__":
    unittest.main()
