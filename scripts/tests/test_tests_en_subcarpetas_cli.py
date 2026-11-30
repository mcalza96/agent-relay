"""ESTRUCTURA-TESTS-CLI: ningún test de `cli` queda en la raíz de `scripts/tests`.

Mismo patrón que `test_tests_en_subcarpetas.Movidos.test_sweep`. La constante
`TESTS` (la ruta de la raíz de tests) se importa de ese módulo en vez de copiarla;
su lista de nombres es local al método, así que la de este paquete se declara aquí.
"""
import unittest

try:  # el gate la carga como módulo raíz; `python -m unittest tests....` la dalea
    from tests.test_tests_en_subcarpetas import TESTS
except ImportError:  # pragma: no cover - depende del loader
    from test_tests_en_subcarpetas import TESTS


class Movidos(unittest.TestCase):
    """ESTRUCTURA-TESTS-CLI: ningún test de `cli` queda en la raíz."""

    def test_cli(self):
        nombres = (
            "test_agent_relay_dir", "test_agent_relay_registro",
            "test_ancla_con_pendientes", "test_aprobar_con_preview",
            "test_archivar_concurrencia", "test_archivo_sesiones", "test_bloqueos",
            "test_buzon_anidado_tras_merge", "test_buzon_huerfano",
            "test_cal27_reap", "test_cal29_done", "test_checkout_sin_cambios",
            "test_corte_dw", "test_dev_worktree", "test_dist_modo",
            "test_foco_una_entrada", "test_fondo_a_eventos",
            "test_frontera_cero_nucleo", "test_frontera_cero_opencode",
            "test_frontera_ok_registro", "test_gate_dos_niveles",
            "test_gate_estado_una_linea", "test_gate_tope", "test_gestion",
            "test_hitos_declarados", "test_identidad_por_registro",
            "test_lanzar_msg_estado", "test_linea_descartar", "test_merge_en_cola",
            "test_motor_candados_al_integrar", "test_motor_pr_por_pedido",
            "test_motor_retener", "test_motor_revisar", "test_nucleo_sin_harness",
            "test_pendientes_proyeccion", "test_pipeline_worktree",
            "test_pm_sessions", "test_po_retiro", "test_politica_tests",
            "test_pr_mergeada_rancia", "test_raiz_absoluta_consumidor",
            "test_rama_linea_remota", "test_reap_borrados", "test_reap_costo",
            "test_relay", "test_relay_despacho_directo", "test_relay_entrada_unica",
            "test_retiro_cierre", "test_rojo_en_registro", "test_rojo_sin_fix",
            "test_salida_corta", "test_skill_al_dia_2", "test_wake",
            "test_wake_adapter_fino", "test_wake_nucleo",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )


if __name__ == "__main__":
    unittest.main()
