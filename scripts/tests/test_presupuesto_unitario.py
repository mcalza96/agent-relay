"""Candado PRESUPUESTO-UNITARIO: aviso de unitarios sobre 0,5 s (valor del dueño).

El presupuesto se aplica en scripts/tests/__init__.py (chokepoint: envuelve
unittest.TestCase.run y anota los unitarios que lo exceden; el resumen sale
como `[presupuesto-unitario]` al final de la corrida). Es aviso, no rojo: el
tiempo pared depende de la carga de la máquina (precedente QTEST-6 paso 5
`[tope-por-test]`, test_tope_por_test.py). Estos tests verifican el mecanismo
con reloj simulado, sin dormir 0,5 s: el presupuesto vale 0,5, un unitario
rápido no anota, uno de 0,75 s aparece en el aviso con su id y sus segundos,
y un @integracion de 2,3 s (bajo el tope de 10 s) no entra en unitarios.
"""
import contextlib
import io
import os
import sys
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

import tests  # noqa: E402
from integracion import integracion  # noqa: E402


class RapidoPresupuesto(unittest.TestCase):
    def ejecuta(self):
        pass


@integracion
class LentoIntegracion(unittest.TestCase):
    def ejecuta(self):
        pass


class PresupuestoUnitarioTest(unittest.TestCase):
    def setUp(self):
        self.antes = dict(tests._actual)

    def tearDown(self):
        tests._actual.update(self.antes)

    def test_presupuesto_es_0_5s_valor_del_dueno(self):
        self.assertEqual(tests._PRESUPUESTO_UNITARIO_S, 0.5)

    def _corre_con_reloj(self, caso, dt):
        base_unitarios = len(tests._unitarios_lentos)
        base_tope = len(tests._excesos_tope)
        ticks = iter([1000.0, 1000.0 + dt])
        real = tests._ahora
        tests._ahora = lambda: next(ticks)
        try:
            resultado = unittest.TestResult()
            caso.run(resultado)
            return (resultado, tests._unitarios_lentos[base_unitarios:],
                    tests._excesos_tope[base_tope:])
        finally:
            tests._ahora = real
            del tests._unitarios_lentos[base_unitarios:]
            del tests._excesos_tope[base_tope:]

    def test_unitario_rapido_no_anota(self):
        resultado, unitarios, tope = self._corre_con_reloj(
            RapidoPresupuesto("ejecuta"), 0.1)
        self.assertTrue(resultado.wasSuccessful())
        self.assertEqual(unitarios, [])
        self.assertEqual(tope, [])

    def test_unitario_lento_aparece_en_el_aviso(self):
        # G-412: bajo carga hay 21+ unitarios reales sobre 0,5 s y el resumen
        # global ordena alfabéticamente y corta en 20. Aísla la lista para que
        # el aviso comprobado sea solo el de este test, sin depender del orden
        # ni de cuántos unitarios acumule el resto de la suite.
        anteriores = list(tests._unitarios_lentos)
        tests._unitarios_lentos.clear()
        base = 0
        ticks = iter([1000.0, 1000.75])
        real = tests._ahora
        tests._ahora = lambda: next(ticks)
        try:
            resultado = unittest.TestResult()
            RapidoPresupuesto("ejecuta").run(resultado)
        finally:
            tests._ahora = real
        try:
            self.assertTrue(resultado.wasSuccessful())
            nuevos = tests._unitarios_lentos[base:]
            self.assertEqual(len(nuevos), 1)
            test_id, segundos = nuevos[0]
            self.assertIn("RapidoPresupuesto", test_id)
            self.assertEqual(segundos, 0.75)
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                tests._resumen_tope()
            self.assertIn("[presupuesto-unitario]", buf.getvalue())
            self.assertIn(test_id, buf.getvalue())
        finally:
            tests._unitarios_lentos[:] = anteriores

    def test_integracion_lenta_no_entra_en_presupuesto(self):
        resultado, unitarios, tope = self._corre_con_reloj(
            LentoIntegracion("ejecuta"), 2.3)
        self.assertTrue(resultado.wasSuccessful())
        self.assertEqual(unitarios, [])
        self.assertEqual(tope, [])


if __name__ == "__main__":
    unittest.main()
