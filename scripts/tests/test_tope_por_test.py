"""Candado QTEST-6 paso 5: ningún test individual sobre 10 s (valor del dueño).

El presupuesto se aplica en scripts/tests/__init__.py (chokepoint: envuelve
unittest.TestCase.run y anota los excesos; el resumen sale como
`[tope-por-test]` al final de la corrida). Es aviso, no rojo: el tiempo pared
depende de la carga (ver QTEST-6). Estos tests verifican el mecanismo con
reloj simulado, sin dormir 10 s: el tope vale 10, un test rápido no anota y
uno de 10,5 s sí, con su id y sus segundos.
"""
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import tests  # noqa: E402


class Rapido(unittest.TestCase):
    def ejecuta(self):
        pass


class TopePorTestTest(unittest.TestCase):
    def test_tope_es_10s_valor_del_dueno(self):
        self.assertEqual(tests._TOPE_POR_TEST_S, 10)

    def _corre_con_reloj(self, dt):
        ticks = iter([1000.0, 1000.0 + dt])
        real = tests._ahora
        base = len(tests._excesos_tope)
        tests._ahora = lambda: next(ticks)
        try:
            resultado = unittest.TestResult()
            Rapido("ejecuta").run(resultado)
            nuevos = tests._excesos_tope[base:]
            return resultado, nuevos
        finally:
            tests._ahora = real
            del tests._excesos_tope[base:]

    def test_rapido_no_anota_exceso(self):
        resultado, nuevos = self._corre_con_reloj(0.1)
        self.assertTrue(resultado.wasSuccessful())
        self.assertEqual(nuevos, [])

    def test_lento_anota_id_y_segundos(self):
        resultado, nuevos = self._corre_con_reloj(10.5)
        self.assertTrue(resultado.wasSuccessful())
        self.assertEqual(len(nuevos), 1)
        test_id, segundos = nuevos[0]
        self.assertIn("Rapido", test_id)
        self.assertEqual(segundos, 10.5)


if __name__ == "__main__":
    unittest.main()
