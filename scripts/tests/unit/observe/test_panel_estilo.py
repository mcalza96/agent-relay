"""PANEL-ESTILO: color, barras y semáforo sin dependencias.

Candados del ticket: sin escapes con NO_COLOR/TERM=dumb/sin TTY/--json; la
salida con color, quitados los escapes, es idéntica a la plana en 60/80/120;
en 80 ninguna línea pasa del ancho y `558` no se pega a `ciego`; con cp1252
todo se puede codificar; cada clave de SEMAFORO da el nivel exacto en su
límite; `panel.py` no contiene ningún `\\x1b[3`.
"""
import io
import os
import re
import sys
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
import core.thresholds as umbrales     # noqa: E402
from unit.observe.test_panel_maquina import Base  # noqa: E402


class PaletaTest(unittest.TestCase):
    def test_pintar_sin_modo_o_sin_color_no_emite_escapes(self):
        self.assertEqual(estilo.pintar("12", color=estilo.ROJO), "12")
        self.assertEqual(estilo.pintar("12", color=estilo.ROJO,
                                       modo=estilo.Modo(color=False)), "12")

    def test_pintar_con_color_emite_sgr_y_reset(self):
        resultado = estilo.pintar("12", color=estilo.AMARILLO,
                                  modo=estilo.Modo(color=True))
        self.assertEqual(resultado, f"\x1b[{estilo.AMARILLO}m12{estilo.RESET}")
        self.assertEqual(estilo.quitar_escapes(resultado), "12")

    def test_detectar_sin_tty_no_color(self):
        self.assertFalse(estilo.detectar(tty=False, salida=io.StringIO()).color)

    def test_no_color_con_cualquier_valor_no_vacio(self):
        with mock.patch.dict(os.environ, {"NO_COLOR": "0", "TERM": "xterm"}):
            self.assertFalse(estilo.detectar(tty=True, salida=io.StringIO()).color)

    def test_term_dumb_no_color(self):
        with mock.patch.dict(os.environ, {"NO_COLOR": "", "TERM": "dumb"}):
            self.assertFalse(estilo.detectar(tty=True, salida=io.StringIO()).color)

    def test_json_no_color(self):
        with mock.patch.dict(os.environ, {"NO_COLOR": "", "TERM": "xterm"}):
            self.assertFalse(estilo.detectar(tty=True, salida=io.StringIO(),
                                             json_mode=True).color)

    def test_con_tty_y_term_normal_si_hay_color(self):
        with mock.patch.dict(os.environ, {"NO_COLOR": "", "TERM": "xterm"}):
            self.assertTrue(estilo.detectar(tty=True, salida=io.StringIO()).color)


class MarcaBarraTest(unittest.TestCase):
    def test_marcas_viajan_sin_color(self):
        self.assertEqual(estilo.marca("regular"), "▲")
        self.assertEqual(estilo.marca("malo"), "✖")
        self.assertEqual(estilo.marca("bueno"), "")
        self.assertEqual(estilo.marca("ciego"), "")

    def test_fallback_ascii_sin_unicode(self):
        ascii_ = estilo.Modo(color=True, unicode=False)
        self.assertEqual(estilo.marca("regular", modo=ascii_), "!")
        self.assertEqual(estilo.marca("malo", modo=ascii_), "X")
        barra = estilo.barra(4, 8, modo=ascii_)
        self.assertEqual(estilo.quitar_escapes(barra), "####....")

    def test_barra_con_octavos_y_color_de_semforo(self):
        modo = estilo.Modo(color=True, unicode=True)
        barra = estilo.barra(0.5, 1, color=estilo.VERDE, modo=modo)
        self.assertEqual(estilo.quitar_escapes(barra), "████░░░░")
        self.assertIn(f"\x1b[{estilo.VERDE}m████", barra)
        self.assertIn(f"\x1b[{estilo.ATENUADO}m░░░░", barra)

    def test_barra_sin_dato_esta_vacia(self):
        self.assertEqual(estilo.barra(None, 10), "")
        self.assertEqual(estilo.barra(1, 0), "")

    def test_alinear_antes_de_pintar_mantiene_el_ancho(self):
        modo = estilo.Modo(color=True, unicode=True)
        plano = panel._alinear("1", 7)
        coloreado = panel._alinear("1", 7, modo=modo, color=estilo.ROJO)
        self.assertEqual(len(plano), 7)
        self.assertEqual(estilo.ancho_visible(coloreado), 7)
        self.assertEqual(estilo.quitar_escapes(coloreado), plano)


class UmbralesTest(unittest.TestCase):
    def test_limites_exactos_de_cada_clave(self):
        for clave, regla in umbrales.SEMAFORO.items():
            bueno, regular = regla["bueno"], regla["regular"]
            if regla["sentido"] == "menor":
                esperado = ("bueno", "regular", "malo")
                valores = (bueno, regular, regular + 0.01)
            else:
                esperado = ("bueno", "regular", "malo")
                valores = (bueno, regular, regular - 0.01)
            for valor, nivel in zip(valores, esperado):
                self.assertEqual(umbrales.nivel(clave, valor), nivel,
                                 f"{clave} con {valor} debe ser {nivel}")

    def test_sin_dato_da_ciego_nunca_malo(self):
        for clave in umbrales.SEMAFORO:
            self.assertEqual(umbrales.nivel(clave, None), "ciego", clave)
            self.assertEqual(umbrales.nivel(clave, True), "ciego", clave)

    def test_tabla_es_unico_punto_de_edicion(self):
        self.assertNotIn("SEMAFORO", vars(panel))
        self.assertTrue(all("sentido" in r and "bueno" in r and "regular" in r
                            for r in umbrales.SEMAFORO.values()))


class SalidaTest(Base):
    """Salida real sobre la foto de prueba, con color forzado por doble."""

    def foto_con_ciego(self):
        """En `ticks`, 1h trae 558 y hoy no cubre: hoy dice `ciego`."""
        foto = self.foto()
        foto["cobertura"]["ticks"] = {"ciego": False, "registro": "ticks",
                                      "cubre_hoy": False, "desde": None}
        foto["ventanas"]["1h"]["fondo"]["ticks_omitidos"]["total"] = 558
        foto["ventanas"]["hoy"]["fondo"]["ticks_omitidos"]["total"] = None
        return foto

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_tty_y_con_no_color_no_hay_escapes(self):
        self.fixtures()
        sin_tty = io.StringIO()
        rc = panel.main([self.gestion], reloj=self.reloj(), dormir=lambda s: None,
                        tty=False, salida=sin_tty)
        self.assertEqual(rc, 0)
        self.assertNotIn("\x1b", sin_tty.getvalue())
        with mock.patch.dict(os.environ, {"NO_COLOR": "1"}):
            con_no_color = io.StringIO()
            rc = panel.main([self.gestion, "--una-vez"], reloj=self.reloj(),
                            dormir=lambda s: None, tty=True, salida=con_no_color)
        self.assertEqual(rc, 0)
        self.assertNotIn("\x1b", con_no_color.getvalue())

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_json_no_lleva_escapes(self):
        self.fixtures()
        salida = io.StringIO()
        with mock.patch.dict(os.environ, {"NO_COLOR": "", "TERM": "xterm"}):
            rc = panel.main([self.gestion, "--json", "--refrescos", "1"],
                            reloj=self.reloj(), dormir=lambda s: None,
                            tty=True, salida=salida)
        self.assertEqual(rc, 0)
        self.assertNotIn("\x1b", salida.getvalue())

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_plano_identico_quitados_escapes_en_60_80_120(self):
        self.fixtures()
        foto = self.foto()
        plano = estilo.Modo(color=False, unicode=True)
        con_color = estilo.Modo(color=True, unicode=True)
        for ancho in (60, 80, 120):
            texto = panel.render(foto, ancho, modo=plano)
            teñido = panel.render(foto, ancho, modo=con_color)
            self.assertIn("\x1b[", teñido, ancho)
            self.assertNotIn("\x1b", texto, ancho)
            self.assertEqual(estilo.quitar_escapes(teñido), texto, ancho)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_ancho_80_sin_lineas_largas_y_numeros_enteros(self):
        foto = self.foto_con_ciego()
        for modo in (estilo.Modo(color=False, unicode=True),
                     estilo.Modo(color=True, unicode=True)):
            texto = panel.render(foto, 80, modo=modo)
            self.assertTrue(all(estilo.ancho_visible(x) <= 80
                                for x in texto.splitlines()))
            plano = estilo.quitar_escapes(texto)
            self.assertIn("558", plano)
            self.assertNotIn("558CIEGO", plano)
            self.assertIn("558  ciego", plano)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_cp1252_todo_el_texto_se_puede_codificar(self):
        self.fixtures()
        foto = self.foto()
        modo = estilo.Modo(color=True, unicode=False)
        for ancho in (60, 80, 120):
            texto = panel.render(foto, ancho, modo=modo)
            texto.encode("cp1252")
            self.assertNotIn("▲", texto)
            self.assertNotIn("█", texto)
        pestanas = panel._barra_pestanas(["Global", "proy"], 0, 80, modo)
        pestanas.encode("cp1252")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_ciego_es_atenuado_nunca_rojo(self):
        texto = panel.render(self.foto_con_ciego(), 120,
                             modo=estilo.Modo(color=True, unicode=True))
        hallado = re.search(r"\x1b\[([0-9;]*)m\s*ciego", texto)
        self.assertIsNotNone(hallado)
        self.assertIn("2", hallado.group(1).split(";"))
        self.assertNotIn(str(estilo.ROJO), hallado.group(1).split(";"))

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_marcas_de_semforo_viven_en_el_texto_plano(self):
        self.fixtures()
        foto = self.foto()
        foto["ventanas"]["hoy"]["gate"]["flaky"] = 3
        texto = panel.render(foto, 120, modo=estilo.Modo(color=False, unicode=True))
        self.assertIn("✖ 3", texto)
        foto["ventanas"]["hoy"]["gate"]["flaky"] = 1
        texto = panel.render(foto, 120, modo=estilo.Modo(color=False, unicode=True))
        self.assertIn("▲ 1", texto)


class EstructuraTest(unittest.TestCase):
    def test_panel_no_contiene_codigo_de_color(self):
        fuente = os.path.join(HERE, "..", "observe/panel.py")
        with open(fuente, encoding="utf-8") as f:
            texto = f.read()
        self.assertNotIn("\\x1b[3", texto)
        self.assertIn("import observe.style as estilo", texto)

    def test_los_colores_viven_solo_en_estilo(self):
        fuente = os.path.join(HERE, "..", "observe/style.py")
        with open(fuente, encoding="utf-8") as f:
            texto = f.read()
        for codigo in ("ACENTO = 36", "VERDE = 32", "AMARILLO = 33", "ROJO = 31"):
            self.assertIn(codigo, texto)


if __name__ == "__main__":
    unittest.main()
