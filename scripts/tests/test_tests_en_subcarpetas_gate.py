"""ESTRUCTURA-TESTS-GATE: el candado de este paquete vive en archivo propio.

Enmienda PARALELO: el caso `Movidos.test_gate` no se agrega al compartido
`test_tests_en_subcarpetas.py`, que todos los TESTS-* editaban en la misma
clase y chocaban en git. Sigue el patrón de `Movidos.test_sweep` y toma
`TESTS` del compartido sin copiarlo.
"""
import unittest

try:  # el gate la carga como módulo raíz; `python -m unittest tests....` la dalea
    from tests.test_tests_en_subcarpetas import TESTS
except ImportError:  # pragma: no cover - depende del loader
    from test_tests_en_subcarpetas import TESTS


class Movidos(unittest.TestCase):
    """ESTRUCTURA-TESTS-GATE: ningún test de `gate` queda en la raíz."""

    def test_gate(self):
        nombres = (
            "test_adapters_equilibrio",
            "test_base_roja_una_vez",
            "test_cache_arbol_base",
            "test_candados",
            "test_candados_base_pr",
            "test_conteo_canarios",
            "test_costo_recursos",
            "test_drenar_solo_fondo",
            "test_entrega_sin_inanicion",
            "test_entrega_sobre_fusion",
            "test_fondo_recarga",
            "test_frontera",
            "test_frontera_base_comun",
            "test_frontera_cero_capa",
            "test_frontera_cero_cierre",
            "test_frontera_mismo_arbol",
            "test_gate_al_encolar",
            "test_gate_base_cache",
            "test_gate_base_real",
            "test_gate_cola",
            "test_gate_cola_reemplazo",
            "test_gate_compartidos_config",
            "test_gate_concurrencia_config",
            "test_gate_contrato",
            "test_gate_cosecha",
            "test_gate_entorno",
            "test_gate_entrega_sobre_linea",
            "test_gate_fallos",
            "test_gate_fases",
            "test_gate_globales",
            "test_gate_incremental_completo",
            "test_gate_junit_fallos",
            "test_gate_log_fiel",
            "test_gate_nucleo",
            "test_gate_ok_con_fallos",
            "test_gate_pedido_vivo",
            "test_gate_proceso_por_pedido",
            "test_gate_rojo_con_causa",
            "test_gate_salida_por_hilo",
            "test_gate_transitorio",
            "test_gate_turno_rota",
            "test_gate_verde_con_conteo",
            "test_junit_obligatorio",
            "test_junit_subtest",
            "test_linea_gate_combinado",
            "test_linea_roja_bloquea",
            "test_poda_duraciones",
            "test_refactor_no_crece",
            "test_relevo_drenador",
            "test_rojo_carga_legitima",
            "test_rojo_import_nombre",
            "test_rojo_incremental_mudo",
            "test_rojo_junit_con_errores",
            "test_rojo_por_contrato",
            "test_rojo_reuso",
            "test_rojo_sin_fix_aislado",
            "test_rojo_sin_fix_generico",
            "test_rojo_sin_fix_init",
            "test_rojo_sin_init",
            "test_suite_paralela",
            "test_suite_sin_hijos_sueltos",
            "test_suite_una_vez",
            "test_sync_solo_conflicto",
            "test_tiempos_junit",
            "test_tope_al_mergear",
            "test_trinquete",
            "test_un_solo_drenador",
            "test_veredicto_un_juez",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )


if __name__ == "__main__":
    unittest.main()
