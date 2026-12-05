"""PANEL-PULSO-COMPACTO: ROLES en 3 filas, tokens K/M/B/T y MAQUINA en tabla.

Candados del pedido: con 2 proyectos falsos la vista contraída tiene 3 filas
por proyecto y Enter sobre PM abre el detalle; 999/1500/355M/2,1B/3T salen de
un solo formateador; con 4 node de devs y 1 Python de gate el top tiene 2
filas agrupadas por rol. Sin sesión, sin capturas y sin procesos reales.
"""
import inspect
import os
import sys
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
import observe.keys as teclado      # noqa: E402

PLANO = estilo.Modo(color=False, unicode=True)


def fila_rol(rol, buzon, modelo, uno, hoy, ciego=False, cache=90):
    return {"rol": rol, "buzon": buzon, "harness": "claude", "modelo": modelo,
            "n": 1, "1h": {"tokens": uno, "cache_pct": cache},
            "hoy": {"tokens": hoy, "cache_pct": cache}, "ciego": ciego}


class RegistroVacio:
    """Sin gestiones registradas: el panel se arma sin leer archivos."""

    def lista(self, casa):
        return []


class CompactoTest(unittest.TestCase):
    def foto(self):
        return {
            "t": 0.0,
            "maquina": {"cubierto": True, "carga_1m": 7.1, "carga_5m": 6.0,
                        "carga_15m": 5.0, "ncpu": 10, "mem_total_mb": 1000,
                        "mem_libre_mb": 200, "mem_recuperable_mb": 100,
                        "top": []},
            "roles": [
                {"nombre": "proy-a", "filas": [
                    fila_rol("po", "PO-x", "opus", 100, 200),
                    fila_rol("pm", "PM-uno", "sonnet", 1000, 2000),
                    fila_rol("pm", "PM-dos", "sonnet", 500, 500),
                    fila_rol("pm", None, "claude", None, None, ciego=True),
                    fila_rol("dev", None, "hy4", 100, 300),
                    fila_rol("dev", None, "claude", None, None, ciego=True),
                ]},
                {"nombre": "proy-b", "filas": [
                    fila_rol("PO", "PO-y", "opus", 10, 20),
                    fila_rol("PM-x", "PM-tres", "sonnet", 10, 20),
                    fila_rol("dev", None, "hy4", 10, 20),
                ]},
            ],
        }

    def test_unidades_con_tres_cifras_significativas(self):
        casos = ((999, "999"), (1500, "1,5K"), (354929000, "355M"),
                 (2.1e9, "2,1B"), (3e12, "3T"), (20056900, "20,1M"))
        for valor, esperado in casos:
            self.assertEqual(panel._n(valor), esperado, valor)

    def test_una_sola_funcion_formatea_las_columnas_de_tokens(self):
        codigo = inspect.getsource(panel)
        self.assertIn("def _dato(valor, fmt=_n", codigo)
        roles = inspect.getsource(panel._bloque_roles)
        self.assertIn("_n(suma(", roles)
        self.assertIn("estilo.tabla(", roles)
        self.assertNotIn("plano", roles)
        devs = inspect.getsource(panel._bloque_devs)
        self.assertEqual(devs.count("_dato("), 8)
        self.assertEqual(devs.count('ciego="ciego"') + devs.count(', "ciego")'), 8)

    def test_tres_filas_por_proyecto_contraidas(self):
        texto = "\n".join(panel._bloque_roles(self.foto(), 120, PLANO))
        for rol in ("PO", "PM", "DEV"):
            self.assertEqual(texto.count(rol + "+"), 2, rol)
        self.assertNotIn("PM-uno", texto)
        self.assertNotIn("PM-dos", texto)

    def test_enter_sobre_pm_abre_detalle_y_vuelve_a_contraer(self):
        pestanas = panel.PanelPestanas(registro=RegistroVacio())
        pestanas.fotos = [self.foto()]
        self.assertEqual(pestanas.fila, 0)
        self.assertIsNone(pestanas.abierta)
        pestanas.cambiar("↓")
        self.assertEqual(pestanas.fila, 1)
        self.assertIsNone(pestanas.abierta)
        pestanas.cambiar(teclado.ENTER[0])
        self.assertEqual(pestanas.abierta, 1)
        abierto = estilo.quitar_escapes(pestanas.dibujar(120))
        self.assertIn("PM-uno", abierto)
        self.assertIn("PM-dos", abierto)
        self.assertIn("PM-", abierto)          # la fila elegida queda abierta
        pestanas.cambiar(teclado.ENTER[1])
        self.assertIsNone(pestanas.abierta)
        cerrado = estilo.quitar_escapes(pestanas.dibujar(120))
        self.assertNotIn("PM-uno", cerrado)
        self.assertNotIn("PM-dos", cerrado)

    def test_filas_ciego_duplicadas_se_funden_en_su_rol(self):
        foto = {"roles": [{"nombre": "proy-c", "filas": [
            fila_rol("po", None, "claude", None, None, ciego=True),
            fila_rol("po", None, "claude", None, None, ciego=True),
            fila_rol("pm", "PM-uno", "sonnet", 100, 200),
        ]}]}
        contraida = "\n".join(panel._bloque_roles(foto, 120, PLANO))
        self.assertEqual(contraida.count("PO+"), 1)
        abierta = "\n".join(panel._bloque_roles(foto, 120, PLANO, abierta=0))
        self.assertEqual(sum(1 for x in abierta.splitlines()
                             if x.strip().startswith("po")), 2)

    def test_maquina_tabla_cpu_memoria_y_top_agrupado(self):
        maquina = self.foto()["maquina"]
        maquina["top"] = (
            [{"nombre": "node", "cpu": 10, "rss_mb": 100,
              "dueno": "dev PANEL-1"}] * 4 +
            [{"nombre": "Python", "cpu": 2, "rss_mb": 20,
              "dueno": "gate G-461"}])
        lineas = panel._bloque_maquina_tabla(maquina, 120, PLANO)
        texto = "\n".join(lineas)
        self.assertIn("71 %", texto)          # 7,1 sobre 10 CPUs
        self.assertIn("↑", texto)             # tendencia contra 15 min
        self.assertIn("70 %", texto)          # (1000-200-100)/1000
        self.assertEqual(texto.count("dev PANEL-1"), 1)
        self.assertEqual(texto.count("gate G-461"), 1)
        self.assertIn("40%", texto)
        self.assertIn("400 MB", texto)
        self.assertIn("20 MB", texto)
        self.assertTrue(all(estilo.ancho_visible(x) <= 120 for x in lineas))
        self.assertIn("estilo.tabla(", inspect.getsource(panel._bloque_maquina_tabla))

    def test_maquina_sin_productor_dice_ciego_en_la_tabla(self):
        lineas = panel._bloque_maquina_tabla({"cubierto": False}, 80, PLANO)
        texto = "\n".join(lineas)
        self.assertIn("MAQUINA", texto)
        self.assertEqual(texto.count("CIEGO:carga"), 4)
        self.assertTrue(all(estilo.ancho_visible(x) <= 80 for x in lineas))

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_suites_del_proyecto_es_la_cola_no_el_evento_de_carga(self):
        """Enmienda 2 (M-1540): 3 `corriendo` y 0 procesos de suite dan 3."""
        import datetime
        import json
        import tempfile
        import observe.pulse as pulso
        import core.records as registros

        ahora = datetime.datetime(2026, 11, 26, 15, 30,
                                  tzinfo=datetime.timezone.utc)
        with tempfile.TemporaryDirectory() as gestion:
            os.makedirs(os.path.join(gestion, ".sesiones"))
            os.makedirs(os.path.join(gestion, "inbox", ".lanzar"))
            with open(registros.ruta(gestion, "gate-cola"), "w",
                      encoding="utf-8") as f:
                for n in range(3):
                    f.write(json.dumps({"id": f"ped-{n}", "ticket": f"T-{n}",
                                        "estado": "corriendo"}) + "\n")
            with open(registros.ruta(gestion, "carga"), "w",
                      encoding="utf-8") as f:
                f.write(json.dumps({"ts": ahora.isoformat(), "devs": 0,
                                    "suites": 0, "carga_1m": 0.0}) + "\n")

            foto = pulso.foto(gestion, ahora=ahora)
            self.assertEqual(foto["ahora"]["carga"]["suites"], 0)  # sin procesos
            self.assertEqual(foto["ahora"]["carga"]["suites_cola"], 3)
            resumen = panel._resumen({"nombre": "app", "gestion": gestion,
                                      "foto": foto})
            self.assertEqual(resumen["suites"], 3)
            lineas = [l for l in panel._bloque_proyectos([resumen], 120, PLANO)
                      if l.strip()]
            cabecera, fila = lineas[0], lineas[1]
            col = cabecera.index("suites")       # la cabecera rotula; el valor va pelado
            self.assertEqual(fila[col:col + len("suites")].strip(), "3", fila)

    def test_global_conserva_la_tabla_de_proyectos(self):
        """El dueño (2026-11-26) la pidió de vuelta: PANEL-PULSO-COMPACTO la sacó de Global."""
        resumen = {"nombre": "app", "gestion": "/g/app-gestion", "devs": 4, "suites": 2,
                   "atascos": 1, "prs_espera": 3, "merges_hoy": 7}
        texto = panel.render_global({"maquina": None, "proyectos": [resumen], "roles": []},
                                    120, PLANO)
        cabecera = next(l for l in texto.splitlines() if "suites" in l)
        for col in ("devs", "suites", "atascos", "PRs en espera", "mergeadas hoy"):
            self.assertIn(col, cabecera)
        self.assertIn("app · app-gestion", texto)


if __name__ == "__main__":
    unittest.main()
