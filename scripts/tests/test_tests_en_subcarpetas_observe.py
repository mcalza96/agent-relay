"""ESTRUCTURA-TESTS-OBSERVE: ningún test de `observe` queda en la raíz de `scripts/tests`.

Enmienda PARALELO (claude, PO, 2026-11-29 23:30; OK del dueño «Si, ok»): el caso
vive en archivo propio porque los TESTS-* compartían la clase `Movidos` de
`test_tests_en_subcarpetas.py` y chocaban en git. Sigue el patrón de
`test_tests_en_subcarpetas.Movidos.test_sweep` y toma `TESTS` del compartido sin
copiarlo; la lista de nombres es local al método, igual que en los otros paquetes.
"""
import unittest

try:  # el gate la carga como módulo raíz; `python -m unittest tests....` la dalea
    from tests.test_tests_en_subcarpetas import TESTS
except ImportError:  # pragma: no cover - depende del loader
    from test_tests_en_subcarpetas import TESTS


class Movidos(unittest.TestCase):
    """ESTRUCTURA-TESTS-OBSERVE: ningún test de `observe` queda en la raíz."""

    def test_observe(self):
        nombres = (
            "test_auditoria", "test_carga_en_fondo", "test_check_report",
            "test_comparar_harness", "test_dream", "test_dream_ciclo",
            "test_dream_observa", "test_dream_pmpo", "test_dream_poda",
            "test_dream_umbrales", "test_estado_no_es_mensaje", "test_estado_por_rol",
            "test_firmas", "test_frontera_cero_rol", "test_gate_no_repite",
            "test_lanzamientos_un_lector", "test_medir_buzon", "test_mejora",
            "test_merge_rechazo_fila", "test_observa_ciegos_d9", "test_observa_devs",
            "test_panel", "test_panel_ancho", "test_panel_cola",
            "test_panel_cola_tickets", "test_panel_compacto", "test_panel_estilo",
            "test_panel_gates_en_cola", "test_panel_lineas_global", "test_panel_maquina",
            "test_panel_pestanas", "test_panel_po_pms", "test_panel_razones",
            "test_panel_tabla", "test_poda_registros", "test_pulso",
            "test_pulso_ciclo", "test_pulso_conteos", "test_pulso_costo",
            "test_pulso_en_curso", "test_pulso_lineas", "test_pulso_merges_reales",
            "test_pulso_relojes", "test_pulso_tokens", "test_pulso_tokens_harness",
            "test_recibo_un_lector", "test_registros", "test_tablero_dream",
            "test_vivos_un_conteo",
        )
        for nombre in nombres:
            self.assertFalse(
                (TESTS / f"{nombre}.py").exists(),
                f"{nombre}.py sigue en la raíz de scripts/tests/",
            )


if __name__ == "__main__":
    unittest.main()
