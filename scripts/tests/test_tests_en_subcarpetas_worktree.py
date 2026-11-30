"""ESTRUCTURA-TESTS-WORKTREE: el candado de este paquete vive en archivo propio.

Enmienda PARALELO del PO: el caso `Movidos.test_worktree` no se agrega al
compartido `test_tests_en_subcarpetas.py`, que todos los TESTS-* editaban en la
misma clase y chocaban en git. Sigue el patrón de `Movidos.test_sweep` y toma
`TESTS` del compartido sin copiarlo.
"""
import unittest

from test_tests_en_subcarpetas import TESTS  # noqa: E402


class Movidos(unittest.TestCase):
    def test_worktree(self):
        """ESTRUCTURA-TESTS-WORKTREE: ningún test de `worktree` queda en la raíz."""
        nombres = (
            "test_aprobaciones", "test_avisos_viejos", "test_cerrar_sin_worktree", "test_cierre_por_pr_mergeada",
            "test_cierre_sin_checkout", "test_cierre_untracked", "test_cita_persiste", "test_congela",
            "test_congela_en_codigo", "test_copia_por_hash", "test_descartar_detiene_dev", "test_despliegue",
            "test_dev_termina_al_entregar", "test_ejec_lf", "test_encolar_al_dia", "test_entrega_suite",
            "test_estado_sin_retroceso", "test_firma_delta", "test_firma_identidad", "test_firma_roles_unidos",
            "test_flujo_pr_canonico", "test_frontera_en_entregar", "test_fusion_globales", "test_gate_cache",
            "test_gate_fuera_candado", "test_gate_origen", "test_git_inmutable", "test_idle_puerto",
            "test_integrar_registra", "test_integrar_sin_autobloqueo", "test_lanzables_archivados", "test_lanzar_dependencias",
            "test_linea_cierre_por_pr_head", "test_linea_pedidos_vivos", "test_linea_pr_cerrada", "test_linea_quieta_con_pr",
            "test_linea_quieta_dev_vivo", "test_linea_solo_codigo", "test_merge_al_registrar", "test_merge_auto",
            "test_merge_auto_robusto", "test_merge_firma_heredada", "test_merge_fusion", "test_merge_rapido",
            "test_merge_rechazo_linea", "test_merge_sin_regate_selectivo", "test_motor_avanzar", "test_motor_encender",
            "test_motor_idle_por_recibo", "test_motor_reconciliar", "test_motor_registrar", "test_po_tecnico",
            "test_pr_atrasada_aviso", "test_pr_atrasada_sin_rebote", "test_pr_watch", "test_predecesor_en_linea",
            "test_preview_login_y_cierre", "test_preview_process", "test_quietud_con_gates", "test_recibo_verified_mergeado",
            "test_recibos_una_pasada", "test_recibos_vigentes", "test_regate_arbol_fusionado", "test_registro_merge_base",
            "test_retirar_sin_entrega", "test_rojo_solo_tests", "test_roles", "test_ruteo_por_clase",
            "test_solape_vigente", "test_status_depende", "test_suite_al_mergear", "test_supersede_al_entregar",
            "test_tablero_en_codigo", "test_tecnica_directa", "test_ticket_previo", "test_transicion_unica",
            "test_acelerar_despertar",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )


if __name__ == "__main__":
    unittest.main()
