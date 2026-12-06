"""PANEL-ANCHO: fila AHORA y conteos de 1h reales en el bloque DEVS.

Candados del ticket: con 2 devs vivos ninguna fila del bloque DEVS lleva «—»
y el 2 aparece en la fila AHORA; un modelo con 3 sesiones en la última hora
muestra 3 en la columna «1h». «—» queda solo para «no aplica» y CIEGO para
«sin productor».
"""
import os
import sys
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.panel as panel       # noqa: E402
import core.records as registros   # noqa: E402
from unit.observe.test_panel_maquina import Base   # noqa: E402


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class AnchoTest(Base):
    def test_dos_devs_vivos_sin_guion_y_con_el_dos_en_ahora(self):
        """Rojo sin el fix: los valores de ahora estaban en «hoy» y «1h» decía «—»."""
        self.fixtures()
        ahora = panel._ahora(self.foto())[0]
        self.assertIn("AHORA  vivos 2", ahora)
        filas = panel._bloque_devs(self.foto())
        self.assertFalse(any("—" in fila for fila in filas), filas)

    def test_modelo_con_tres_sesiones_en_1h_muestra_tres(self):
        """Rojo sin el fix: la columna «1h» del modelo era el literal «—»."""
        self.escribir("metricas", [
            {"inicio": self.iso(970), "rol": "pm"},
        ] + [{"inicio": self.iso(minutos), "rol": "dev",
              "gen_ai.request.model": "modelo-tres", "duracion_s": 60}
             for minutos in (2, 5, 9)])
        filas = panel._bloque_devs(self.foto())
        fila = [f for f in filas if f.strip().startswith("modelo-tres")]
        self.assertEqual(len(fila), 1, filas)
        self.assertRegex(fila[0], r"^modelo-tres\s+3\s")

    def test_sin_registro_la_medicion_en_vivo_llena_ahora(self):
        """Sin registro de carga manda la medición al pintar, nunca «—» ni CIEGO."""
        self.fixtures()
        os.remove(registros.ruta(self.gestion, "carga"))
        ahora = panel._ahora(self.foto())[0]
        self.assertIn("vivos 2", ahora)
        self.assertIn("suites 0", ahora)   # medido al pintar: 0, no un CIEGO heredado
        self.assertNotIn("CIEGO", ahora)
        self.assertNotIn("hist", ahora)
        self.assertNotIn("—", ahora)
        self.assertFalse(any("—" in f for f in panel._bloque_devs(self.foto())))


if __name__ == "__main__":
    unittest.main()
