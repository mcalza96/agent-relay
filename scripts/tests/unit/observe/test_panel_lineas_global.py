"""PANEL-SIN-LINEAS-GLOBAL: la pestaña Global no dibuja «LÍNEAS hoy».

Candado negativo: aunque la foto traiga `lineas.hoy` con filas, `render_global`
no incluye el bloque de líneas. Sin discos ni estados reales de máquina.
"""
import unittest

import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402

PLANO = estilo.Modo(color=False, unicode=True)

FILA = {"pm": "PM-uno", "harness": "claude", "desp": 120.0,
        "lanz": 2, "relanz": 1, "merges": 3, "tok_devs": 4500,
        "tok_pm": 900, "tok_por_merge": 1500}


class LineasGlobalTest(unittest.TestCase):
    def test_global_no_muestra_lineas_hoy(self):
        """La foto trae `lineas.hoy` con filas; Global no las dibuja."""
        foto = {"maquina": None, "proyectos": [], "roles": [],
                "lineas": {"hoy": [FILA]}}
        self.assertEqual(foto["lineas"]["hoy"], [FILA])
        texto = panel.render_global(foto, 120, PLANO)
        self.assertNotIn("LÍNEAS hoy", texto)
        self.assertNotIn("PM-uno", texto)


if __name__ == "__main__":
    unittest.main()
