"""ESTRUCTURA-TESTS-MAILBOX: el candado de este paquete vive en archivo propio.

Enmienda PARALELO del PO: el caso `Movidos.test_mailbox` no se agrega al
compartido `test_tests_en_subcarpetas.py`, que todos los TESTS-* editaban en la
misma clase y chocaban en git. Sigue el patrón de `Movidos.test_sweep` y toma
`TESTS` del compartido sin copiarlo.
"""
import unittest

from test_tests_en_subcarpetas import TESTS  # noqa: E402


class Movidos(unittest.TestCase):
    def test_mailbox(self):
        """ESTRUCTURA-TESTS-MAILBOX: ningún test de `mailbox` queda en la raíz."""
        nombres = (
            "test_check_cita", "test_control", "test_descartado_no_bloquea",
            "test_despertar_falla", "test_escala_dueno", "test_etiqueta_accion",
            "test_inbox", "test_pm_sigue_con_pr", "test_po_alias",
            "test_proyecto_sin_registro", "test_quieto_en_linea",
            "test_send_destino_valido", "test_sistema_sin_respuesta", "test_zombis_pty",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )


if __name__ == "__main__":
    unittest.main()
