"""PANEL-LINEAS-GLOBAL: el agregado de máquina escribe `lineas` como dict.

Candados del ticket: la foto del agregado sale con `{"hoy": [...]}` (la misma
forma que la vista de un proyecto) y `render_global` dibuja LÍNEAS con las
filas de todos los proyectos sin caer en `AttributeError`. Todo con pulsos,
registro y medida de máquina dobles: sin discos ni estados reales de máquina.
"""
import os
import sys
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, ".."))
import estilo       # noqa: E402
import panel        # noqa: E402

PLANO = estilo.Modo(color=False, unicode=True)

FILA_A = {"pm": "PM-uno", "harness": "claude", "desp": 120.0,
          "lanz": 2, "relanz": 1, "merges": 3, "tok_devs": 4500,
          "tok_pm": 900, "tok_por_merge": 1500}
FILA_B = {"pm": "PM-dos", "harness": "codex", "desp": None,
          "lanz": 1, "relanz": 0, "merges": 2, "tok_devs": 800,
          "tok_pm": 200, "tok_por_merge": 400}

MEDIDA = {"cubierto": True, "carga_1m": 7.1, "carga_5m": 6.0, "carga_15m": 5.0,
          "ncpu": 10, "mem_total_mb": 1000, "mem_libre_mb": 200,
          "mem_recuperable_mb": 100, "top": []}


class EstadoFalso:
    """Doble de `pulso.Pulso`: photo y métricas fijas, sin leer nada."""

    def __init__(self, filas):
        self._filas = list(filas)

    def foto(self):
        gates = {"corriendo": 1, "encolados": 0, "antiguo_min": None, "ciego": False}
        devs = {"sesiones": 1, "modelos": {"claude": 1}}
        return {
            "t": 0.0,
            "ahora": {"carga": {"devs": 2, "suites": 3, "gates": gates},
                      "atascos": {}},
            "ventanas": {
                "1h": {"flujo": {"merges": 0}, "devs": devs},
                "hoy": {"flujo": {"merges": 3}, "devs": devs},
            },
            "cobertura": {},
        }

    def relojes(self):
        return [{}]

    def razones(self, foto):
        return None

    def tokens(self):
        return {"roles": []}

    def lineas(self):
        return {"hoy": list(self._filas)}


class RegistroFalso:
    """Doble de `proyectos.lista`: dos gestiones falsas."""

    def lista(self, casa):
        return [{"gestion": "/falso/proy-a", "repo": "/repo/proy-a"},
                {"gestion": "/falso/proy-b", "repo": "/repo/proy-b"}]


class LineasGlobalTest(unittest.TestCase):
    def foto_agregado(self, filas_a, filas_b):
        """Arma la foto del agregado con pulsos y medida dobles."""
        estados = {"/falso/proy-a": EstadoFalso(filas_a),
                   "/falso/proy-b": EstadoFalso(filas_b)}

        def fabricar(gestion, **kwargs):
            return estados[gestion]

        with mock.patch.object(panel.os.path, "isdir", return_value=True), \
             mock.patch.object(panel.pulso, "Pulso", new=fabricar), \
             mock.patch.object(panel.umbrales, "gate_concurrencia_efectiva",
                               return_value=5), \
             mock.patch.object(panel, "_prs_en_espera", return_value=0):
            agregado = panel.PanelMaquina(casa="/falso", registro=RegistroFalso(),
                                          medir=lambda: dict(MEDIDA))
            return agregado.refresco()

    def test_agregado_escribe_lineas_en_forma_dict(self):
        """Candado 1: `{"hoy": [...]}` con las filas de todos los proyectos."""
        foto = self.foto_agregado([FILA_A], [FILA_B])
        self.assertIsInstance(foto["lineas"], dict)
        self.assertEqual(set(foto["lineas"]), {"hoy"})
        self.assertEqual(foto["lineas"]["hoy"], [FILA_A, FILA_B])

    def test_render_global_no_cae_y_muestra_las_lineas_de_todos(self):
        """Candado 2: LÍNEAS se dibuja con PM-uno y PM-dos, sin AttributeError."""
        foto = self.foto_agregado([FILA_A], [FILA_B])
        texto = panel.render_global(foto, 120, PLANO)
        self.assertIn("LÍNEAS hoy · devs de cada PM", texto)
        self.assertIn("PM-uno", texto)
        self.assertIn("PM-dos", texto)


if __name__ == "__main__":
    unittest.main()
