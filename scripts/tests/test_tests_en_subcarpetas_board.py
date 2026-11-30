"""ESTRUCTURA-TESTS-BOARD: el candado de este paquete vive en archivo propio.

Enmienda PARALELO del PO (M-1241): el caso `Movidos.test_board` no se agrega al
compartido `test_tests_en_subcarpetas.py`, que todos los TESTS-* editaban en la
misma clase y chocaban en git. Sigue el patrón de `Movidos.test_sweep` y toma
`TESTS` del compartido sin copiarlo.
"""
import unittest

from test_tests_en_subcarpetas import TESTS  # noqa: E402


class Movidos(unittest.TestCase):
    def test_board(self):
        """ESTRUCTURA-TESTS-BOARD: ningún test de `board` queda en la raíz."""
        nombres = (
            "test_archivar", "test_cierra_trailer", "test_cierre_auto",
            "test_en_main_una_lectura", "test_estado_derivado",
            "test_files_no_juez", "test_plan_derivado",
            "test_recibo_cerrado_deriva", "test_returned_no_pega",
            "test_solape_a_la_linea", "test_status", "test_status_alta",
            "test_status_no_pisa",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )


if __name__ == "__main__":
    unittest.main()
