"""PANEL-PESTANAS: Global y una pestaña por proyecto, con teclado stdlib.

Candados: con `→`, `1` y `q` inyectados los cuadros muestran el proyecto,
después Global y después la salida; entre dos cuadros separados solo por una
tecla el contador de bytes no cambia; `relay panel <gestion> --una-vez` da el
mismo texto que antes del ticket; y una excepción en el bucle deja la terminal
restaurada (doble de `termios`).
"""
import datetime
import io
import os
import re
import sys
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo          # noqa: E402
import observe.panel as panel           # noqa: E402
import observe.keys as teclado_mod  # noqa: E402
from unit.observe.test_panel_maquina import AHORA  # noqa: E402
from unit.observe.test_panel_maquina import BaseMaquina, UNA_GESTION  # noqa: E402


class TecladoFalso:
    """Teclas inyectadas en orden, sin tocar la terminal real."""

    def __init__(self, teclas):
        self.teclas = list(teclas)
        self.leidos = []
        self.cerrado = False

    def activar(self):
        return self

    def leer(self, espera=None):
        self.leidos.append(espera)
        return self.teclas.pop(0) if self.teclas else None

    def cerrar(self):
        self.cerrado = True


class TermiosFalso:
    TCSADRAIN = 2

    def __init__(self):
        self.original = ("termios", 7)
        self.restaurado = None

    def tcgetattr(self, fd):
        return self.original

    def tcsetattr(self, fd, cuando, estado):
        self.restaurado = (fd, cuando, estado)


class TtyFalso:
    def __init__(self):
        self.cbreak = []

    def setcbreak(self, fd):
        self.cbreak.append(fd)


class SelectFalso:
    def __init__(self, fallar=None):
        self.fallar = fallar
        self.esperas = []

    def select(self, entrada, salida, error, espera):
        self.esperas.append(espera)
        if self.fallar is not None:
            raise self.fallar
        return [], [], []           # sin tecla: vence el intervalo


class EntradaFalsa:
    def fileno(self):
        return 11

    def read(self, n=-1):
        return ""


class MsvcrtFalso:
    def __init__(self, teclas):
        self.teclas = list(teclas)
        self.consultas = 0

    def kbhit(self):
        self.consultas += 1
        return bool(self.teclas)

    def getwch(self):
        return self.teclas.pop(0)


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class PestanasTest(BaseMaquina):
    def correr(self, argv, teclado, **kwargs):
        salida = io.StringIO()
        kwargs.setdefault("reloj", self.reloj())
        kwargs.setdefault("dormir", lambda s: None)
        kwargs.setdefault("tty", True)
        kwargs.setdefault("casa", self.casa)
        kwargs.setdefault("salida", salida)
        rc = panel.main(list(argv), teclado=teclado, **kwargs)
        return rc, salida.getvalue()

    @staticmethod
    def cuadros(texto):
        return texto.split("\x1b[H\x1b[2J")[1:]

    def test_flecha_numero_y_salida(self):
        """Candado 1: proyecto → Global → salida, con las teclas inyectadas."""
        self.fixtures()
        self.dos()
        teclado = TecladoFalso(["→", "1", "q"])
        rc, texto = self.correr([self.otra], teclado)
        self.assertEqual(rc, 0)
        cuadros = self.cuadros(texto)
        self.assertEqual(len(cuadros), 3)
        self.assertIn("▌3 proy-b▐", cuadros[0])     # abre en su pestaña
        self.assertIn("▌1 Global▐", cuadros[1])     # → desde la última: Global
        self.assertIn("▌1 Global▐", cuadros[2])     # 1: Global
        self.assertNotIn("▌1 Global▐", cuadros[0])
        self.assertTrue(texto.endswith("\x1b[?25h\x1b[?1049l"))
        self.assertTrue(teclado.cerrado)
        self.assertEqual(teclado.leidos[:3], [2, 2, 2])

    def test_cambiar_de_pestana_no_lee_bytes(self):
        """Candado 2: redibuja la foto en memoria, sin leer nada nuevo."""
        self.fixtures()
        self.dos()
        estado = panel.PanelPestanas(casa=self.casa, ahora=AHORA,
                                     gestion=self.otra)
        estado.refresco()
        antes = estado.maquina.contador.bytes
        self.assertEqual(estado.activa, 2)
        self.assertIsNone(estado.cambiar("→"))
        self.assertEqual(estado.activa, 0)
        self.assertIn("▌1 Global▐", estado.dibujar(120))
        self.assertEqual(estado.maquina.contador.bytes, antes)
        self.assertEqual(estado.dibujar(120), estado.dibujar(120))
        self.assertEqual(estado.maquina.contador.bytes, antes)
        estado.cambiar("1")
        self.assertEqual(estado.activa, 0)
        self.assertEqual(estado.maquina.contador.bytes, antes)
        estado.refresco(AHORA + datetime.timedelta(seconds=1))
        self.assertGreaterEqual(estado.maquina.contador.bytes, antes)

    def test_una_vez_sigue_igual_con_tty(self):
        """Candado 3: una gestión con TTY y --una-vez no abre pestañas."""
        self.fixtures()
        self.una()
        salida = io.StringIO()
        rc = panel.main([self.gestion, "--una-vez"], reloj=self.reloj(),
                        dormir=lambda s: None, tty=True, casa=self.casa,
                        salida=salida)
        self.assertEqual(rc, 0)
        sin_cpu = re.sub(r"[\d,]+(?:\.\d+)? ms CPU", "— ms CPU",
                         salida.getvalue()).rstrip()
        # Con TTY el panel ya emite color (PANEL-ESTILO): se comprueba el MISMO
        # marco quitando escapes, y que los escapes están presentes.
        self.assertEqual(estilo.quitar_escapes(sin_cpu), UNA_GESTION)
        self.assertIn("\x1b[", salida.getvalue())
        self.assertNotIn("▌", salida.getvalue())

    def test_excepcion_en_bucle_restaura_la_terminal(self):
        """Candado 4: el `finally` llama a `tcsetattr` con el estado original."""
        self.fixtures()
        self.dos()
        termios = TermiosFalso()
        tty = TtyFalso()
        select = SelectFalso(fallar=RuntimeError("boom"))
        teclado = teclado_mod.Teclado(
            espera=1.0, entrada=EntradaFalsa(), termios=termios, tty=tty,
            select=select, plataforma="darwin")
        salida = io.StringIO()
        with self.assertRaises(RuntimeError):
            panel.main([], salida=salida, reloj=self.reloj(),
                       dormir=lambda s: None, tty=True, casa=self.casa,
                       teclado=teclado)
        self.assertEqual(tty.cbreak, [11])
        self.assertEqual(termios.restaurado,
                         (11, TermiosFalso.TCSADRAIN, termios.original))
        self.assertEqual(select.esperas, [2.0])   # tope = intervalo de refresco
        self.assertTrue(salida.getvalue().endswith("\x1b[?25h\x1b[?1049l"))

    def test_sin_tecla_vence_el_intervalo_y_el_refresco_lee(self):
        """`leer` con el intervalo como tope: sin tecla se refresca la foto."""
        self.fixtures()
        self.dos()

        class CaducaYubre:
            def __init__(self):
                self.teclas = [None, None, "q"]

            def activar(self):
                return self

            def leer(self, espera=None):
                return self.teclas.pop(0) if self.teclas else "q"

            def cerrar(self):
                pass

        rc, texto = self.correr([], CaducaYubre())
        self.assertEqual(rc, 0)
        self.assertEqual(len(self.cuadros(texto)), 3)

    def test_windows_usa_kbhit_y_flechas_extendidas(self):
        t = teclado_mod.Teclado(espera=0.2, msvcrt=MsvcrtFalso(["\xe0", "M"]),
                                plataforma="win32")
        self.assertEqual(t.leer(), "→")
        t.cerrar()


if __name__ == "__main__":
    unittest.main()
