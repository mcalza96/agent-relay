"""PANEL-PESTAÑA-AL-TIRO: el teclado no espera al refresco.

Candados (todos fallan en main con una aserción, sin importar un módulo nuevo):
una tecla `→` se procesa y redibuja antes de 0,2 s con el refresco aún en curso;
con un refresco en curso no se lanza un segundo y la foto nueva no toca
`activa`, `fila` ni `abierta`; `q` durante el refresco sale antes de 0,2 s con
la terminal restaurada. El refresco lento se simula con un evento con tope:
la frontera T2 prohíbe `time.sleep` real en tests unitarios.
"""
import io
import os
import sys
import threading
import time
import unittest
from unittest import mock
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.panel as panel           # noqa: E402
from unit.observe.test_panel_maquina import AHORA  # noqa: E402
from unit.observe.test_panel_maquina import BaseMaquina  # noqa: E402
from unit.observe.test_panel_pestanas import TecladoFalso  # noqa: E402

LIMITE = 0.2       # ticket: tecla/salida al instante frente a un refresco ocupado
TOPE = 0.5         # duración simulada del refresco (evento con tope, sin sleep real)


class SalidaCronometrada:
    """Guarda cada `write` con su instante y un estado observado en ese momento."""

    def __init__(self, observar=None):
        self.tramos = []          # (monotonic, texto, observación)
        self.observar = observar

    def write(self, texto):
        self.tramos.append((time.monotonic(), texto,
                            self.observar() if self.observar else None))

    def flush(self):
        pass

    def texto(self):
        return "".join(t for _, t, _ in self.tramos)

    def cuadros(self):
        return [(dt, t, obs) for dt, t, obs in self.tramos
                if "\x1b[H\x1b[2J" in t]


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class PestanaAlTiroTest(BaseMaquina):
    def correr(self, argv, teclado, salida):
        return panel.main(list(argv), teclado=teclado, salida=salida,
                          reloj=self.reloj(), dormir=lambda s: None,
                          tty=True, casa=self.casa)

    def test_tecla_durante_refresco_redibuja_al_instante(self):
        self.fixtures()
        self.dos()
        liberar, estado = threading.Event(), {"en_curso": False}
        self.addCleanup(liberar.set)

        def lento(_pestanas, ahora=None):
            estado["en_curso"] = True
            liberar.wait(TOPE)
            estado["en_curso"] = False

        salida = SalidaCronometrada(observar=lambda: estado["en_curso"])
        teclado = TecladoFalso(["→", "q"])
        inicio = time.monotonic()
        with mock.patch.object(panel.PanelPestanas, "refresco", lento):
            rc = self.correr([self.otra], teclado, salida)
        self.assertEqual(rc, 0)
        cuadros = salida.cuadros()
        self.assertGreaterEqual(len(cuadros), 2)
        _, texto, en_curso = cuadros[1]     # el cuadro que sigue a la tecla `→`
        self.assertLess(cuadros[1][0] - inicio, LIMITE)
        self.assertIn("▌1 Global▐", texto)  # la tecla se aplicó en memoria
        self.assertTrue(en_curso)           # el refresco sigue en curso al dibujar

    def test_un_refresco_y_la_foto_nueva_conserva_la_seleccion(self):
        self.fixtures()
        self.dos()
        estado = panel.PanelPestanas(casa=self.casa, ahora=AHORA, gestion=self.otra)
        estado.refresco()
        estado.fila, estado.abierta = 2, 1
        estado.cambiar("→")                 # activa: 2 → 0
        activa, fila, abierta = estado.activa, estado.fila, estado.abierta
        liberar = threading.Event()
        self.addCleanup(liberar.set)
        veces, listo = {"n": 0}, threading.Event()

        def lento(ahora=None):
            veces["n"] += 1
            liberar.wait(TOPE)
            estado.fotos = [{"marca": "nueva"}]   # una referencia, atómica
            listo.set()

        estado.refresco = lento             # parche en la instancia, sin módulo nuevo
        teclado = TecladoFalso([None, None, None, "q"])
        with mock.patch.object(panel, "PanelPestanas", return_value=estado):
            rc = panel.main([self.otra], teclado=teclado, salida=io.StringIO(),
                            reloj=self.reloj(), dormir=lambda s: None,
                            tty=True, casa=self.casa)
        self.assertEqual(rc, 0)
        liberar.set()                       # suelta al hilo, sin espera fija
        self.assertTrue(listo.wait(2))      # una espera con tope
        self.assertEqual(veces["n"], 1)     # con uno en curso, no se lanza otro
        self.assertEqual(estado.fotos[0]["marca"], "nueva")
        self.assertEqual(estado.activa, activa)
        self.assertEqual(estado.fila, fila)
        self.assertEqual(estado.abierta, abierta)

    def test_q_durante_refresco_sale_y_restaura_la_terminal(self):
        self.fixtures()
        self.dos()
        liberar = threading.Event()
        self.addCleanup(liberar.set)

        def lento(_pestanas, ahora=None):
            liberar.wait(TOPE)

        salida = SalidaCronometrada()
        inicio = time.monotonic()
        with mock.patch.object(panel.PanelPestanas, "refresco", lento):
            rc = self.correr([self.otra], TecladoFalso(["q"]), salida)
        total = time.monotonic() - inicio
        self.assertEqual(rc, 0)
        self.assertLess(total, LIMITE)
        self.assertTrue(salida.texto().endswith("\x1b[?25h\x1b[?1049l"))


if __name__ == "__main__":
    unittest.main()
