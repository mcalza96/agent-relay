"""ESTRUCTURA-TESTS-WAKEUP: el caso de este paquete vive en archivo propio.

Enmienda PARALELO: el caso `Movidos.test_wakeup` no se agrega al compartido
`test_tests_en_subcarpetas.py`, que todos los TESTS-* editaban en la misma
clase y chocaban en git. Sigue el patrón de `test_tests_en_subcarpetas.Movidos.
test_sweep` y toma `TESTS` del compartido sin copiarlo; la lista de nombres es
local al método, igual que en los casos de los otros paquetes.
"""
import unittest

try:  # el gate la carga como módulo raíz; `python -m unittest tests....` la dalea
    from tests.test_tests_en_subcarpetas import TESTS
except ImportError:  # pragma: no cover - depende del loader
    from test_tests_en_subcarpetas import TESTS


class Movidos(unittest.TestCase):
    """ESTRUCTURA-TESTS-WAKEUP: ningún test de `wakeup` queda en la raíz."""

    def test_wakeup(self):
        nombres = (
            "test_activos_una_lectura", "test_ancla_una_vez",
            "test_asistente_dueno", "test_compactar_pm_antes",
            "test_costo_fondo", "test_cuota_agotada",
            "test_cupo_demanda_real", "test_cupo_maquina", "test_cupo_real",
            "test_despertar", "test_despertar_con_mensajes",
            "test_despertar_interactivo", "test_despertar_pendiente",
            "test_despertar_puerto", "test_despertar_sin_espera",
            "test_despertar_sin_sesion", "test_driver_claude",
            "test_driver_codex", "test_fondo_sub10",
            "test_frontera_cero_puerto", "test_harness_matriz",
            "test_lanzables", "test_reap_solape", "test_returned_derivado",
            "test_roles_al_llamar", "test_t_sesion", "test_tick_modulo_unico",
            "test_umbrales", "test_wake_arranque",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )


if __name__ == "__main__":
    unittest.main()
