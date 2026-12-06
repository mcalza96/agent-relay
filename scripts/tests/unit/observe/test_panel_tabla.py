"""PANEL-TABLA: una sola función alinea todas las tablas del panel.

Candados: en 60/80/120 ninguna línea pasa del ancho; las celdas numéricas de
la foto de prueba salen enteras y con su unidad («✖ 15,2 m», «3110,3 s»); al
achicar, cae primero la columna de menor prioridad y nunca la primera;
`panel.py` no crece. Sin datos nuevos: la foto sale de `test_panel.Base`.
"""
import os
import sys
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
from unit.observe.test_panel_maquina import Base  # noqa: E402

LINEAS_BASE = 938   # `wc -l scripts/panel.py` en 80bd080 (antes del ticket)


class TablaTest(unittest.TestCase):
    """La primitiva: alinea sobre texto visible y decide por prioridad."""

    COLS = (("a", 4, "<"), ("b", 4, ">"), ("c", 4, ">"))
    FILA = {"a": "AAA", "b": "BBB", "c": "CCC"}

    def test_caben_las_tres_y_el_orden_es_el_de_las_columnas(self):
        self.assertEqual(estilo.tabla(self.COLS, [self.FILA], 14,
                                      separador=" "), ["AAA   BBB  CCC"])

    def test_al_achicar_cae_la_ultima_y_nunca_la_primera(self):
        self.assertEqual(estilo.tabla(self.COLS, [self.FILA], 9,
                                      separador=" "), ["AAA   BBB"])
        self.assertEqual(estilo.tabla(self.COLS, [self.FILA], 4,
                                      separador=" "), ["AAA"])

    def test_una_celda_larga_ensancha_su_columna_sin_cortarse(self):
        cols = (("dato", 7, ">"),)
        self.assertEqual(estilo.tabla(cols, [{"dato": "✖ 15,2 m"}], 40),
                         ["✖ 15,2 m"])

    def test_escapes_no_cuentan_para_el_ancho(self):
        cols = (("dato", 7, ">"),)
        modo = estilo.Modo(color=True, unicode=True)
        coloreado = estilo.tabla(cols, [{"dato": "12"}], 7, modo=modo)[0]
        self.assertEqual(estilo.ancho_visible(coloreado), 7)
        self.assertEqual(estilo.quitar_escapes(coloreado), "     12")


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class SalidaTest(Base):
    """La salida real sobre la foto de prueba, sin sesión ni capturas."""

    def foto_con_unidades(self):
        foto = self.foto()
        foto["ventanas"]["hoy"]["gate"]["espera"]["p90"] = 912   # 15,2 m, malo
        foto["ventanas"]["1h"]["fondo"]["cpu"]["total"] = 3110313  # 3110,3 s
        return foto

    def test_numeros_enteros_y_con_unidad_en_60_80_120(self):
        plano = estilo.Modo(color=False, unicode=True)
        for ancho in (60, 80, 120):
            texto = panel.render(self.foto_con_unidades(), ancho, modo=plano)
            self.assertIn("✖ 15,2 m", texto, ancho)
            self.assertIn("3110,3 s", texto, ancho)

    def test_ninguna_linea_pasa_del_ancho_en_60_80_120(self):
        for ancho in (60, 80, 120):
            for modo in (estilo.Modo(color=False, unicode=True),
                         estilo.Modo(color=True, unicode=True)):
                texto = panel.render(self.foto_con_unidades(), ancho, modo=modo)
                self.assertTrue(all(estilo.ancho_visible(x) <= ancho
                                    for x in texto.splitlines()), ancho)

    def test_ahora_abre_el_cuadro_y_se_fue_la_linea_fija(self):
        self.fixtures()
        texto = panel.render(self.foto(), 120)
        self.assertTrue(texto.splitlines()[0].startswith("AHORA  vivos 2"))
        self.assertNotIn("one-shot", texto)
        self.assertNotIn("T-ONE-SHOT-2", texto)

    def test_tabla_unico_punto_de_alineacion(self):
        fuente = os.path.join(HERE, "..", "observe/panel.py")
        with open(fuente, encoding="utf-8") as f:
            codigo = f.read()
        for vieja in ("_fila", "_rejilla", "_anchos"):
            self.assertNotIn(f"def {vieja}(", codigo, vieja)
        self.assertIn("estilo.tabla(", codigo)

    def test_panel_no_tiene_mas_lineas_que_antes(self):
        fuente = os.path.join(HERE, "..", "observe/panel.py")
        with open(fuente, encoding="utf-8") as f:
            lineas = sum(1 for _ in f)
        self.assertLessEqual(lineas, LINEAS_BASE, lineas)


if __name__ == "__main__":
    unittest.main()
