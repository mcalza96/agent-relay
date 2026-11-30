"""ESTRUCTURA-TESTS-LAUNCHER: ningún test de `launcher` queda en la raíz de `scripts/tests`.

Mismo patrón que `test_tests_en_subcarpetas.Movidos.test_sweep`. El nombre del
paquete va en archivo propio (enmienda PARALELO): los TESTS-* compartían la clase
`Movidos` y chocaban en git. La constante `TESTS` se importa del módulo
compartido en vez de copiarla.
"""
import unittest

try:  # el gate la carga como módulo raíz; `python -m unittest tests....` la dalea
    from tests.test_tests_en_subcarpetas import TESTS
except ImportError:  # pragma: no cover - depende del loader
    from test_tests_en_subcarpetas import TESTS


class Movidos(unittest.TestCase):
    """ESTRUCTURA-TESTS-LAUNCHER: ningún test de `launcher` queda en la raíz."""

    def test_launcher(self):
        nombres = (
            "test_arriendo_en_primitiva", "test_carga_bucle", "test_carga_maquina",
            "test_costo_fondo_tope", "test_cupo_ocioso", "test_drenador_plazo",
            "test_ejec_dp", "test_entrega_en_cola_viva", "test_estado_pedido",
            "test_eventos_sin_reloj", "test_lanzar", "test_lanzar_auto",
            "test_lanzar_no_relanza", "test_lanzar_puerto", "test_lanzar_sesion",
            "test_lanzar_sin_guard", "test_pedido_con_worktree", "test_pedido_sin_recibo",
            "test_pedido_vivo_unico", "test_solape_sin_historia", "test_tick_plazo",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )


if __name__ == "__main__":
    unittest.main()
