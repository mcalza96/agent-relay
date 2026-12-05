"""PULSO-RELOJES: registro único, datos de relojes y tope relativo de CPU.

Candados (ticket + enmienda 19:4x + PANEL-LIVIANO):
1. AST: ninguna cadencia suelta fuera de `umbrales.py`; `RELOJES` son las
   claves de intervalo de `POR_DEFECTO` (no un dict nuevo).
2. Atraso sobre 2 períodos sale rojo en el dato (`nivel`), no en una tabla.
3. Un reloj registrado sin corridas en 1 h sigue en la foto, no se oculta.
4. Los relojes no abren lecturas nuevas: misma cuenta de aperturas con y sin filas.
5. PULSO sobre el 10 % del resto del fondo: dato rojo e intervalo duplicado.
6. Reemplazo de lo que se dibujaba: ninguna vista vuelve a pintar RELOJES.

Sin sesión: dobles de archivo y reloj inyectado, sin git ni capturas.
"""
import ast
import datetime
import inspect
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RAIZ = os.path.dirname(HERE)

# Candado global: `test_una_sola_clave_de_kick_en_todo_el_arbol` recorre
# scripts/ y adapters/ con os.walk; el gate incremental lo corre siempre.
CANDADO_GLOBAL = True

import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
import observe.pulse as pulso        # noqa: E402
import core.records as registros    # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
import core.thresholds as umbrales     # noqa: E402
from unit.observe.test_panel import AbridorContado  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402  # RUST-52: launchable readers go to the binary

AHORA = datetime.datetime(2026, 11, 27, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
PLANO = estilo.Modo(color=False, unicode=True)


class Base(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.gestion = os.path.join(temporal.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))

    def fila(self, tarea, minutos=5, cpu_ms=10, duracion_ms=50, resultado="hizo", n=None):
        fila = {"inicio_s": AHORA.timestamp() - minutos * 60, "tarea": tarea,
                "cpu_ms": cpu_ms, "duracion_ms": duracion_ms,
                "resultado": resultado}
        if n is not None:
            fila["n"] = n
        return fila

    def escribir(self, filas):
        with open(registros.ruta(self.gestion, "costo-fondo"), "w",
                  encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def foto(self, abrir=None):
        return panel.Panel(self.gestion, abrir=abrir, ahora=AHORA).refresco()

    def reloj(self, nombre):
        return next(r for r in self.foto()["relojes"] if r["reloj"] == nombre)

    def sin_tabla(self, foto=None):
        """Reemplazo del candado dibujado: las vistas no muestran RELOJES."""
        foto = foto or self.foto()
        global_foto = dict(foto, maquina=None, proyectos=[], roles=[],
                           lineas={"hoy": []})
        for texto in (panel.render_maquina(foto, 120, PLANO),
                      panel.render(foto, 120, modo=PLANO),
                      panel.render_global(global_foto, 120, PLANO)):
            self.assertNotIn("RELOJES", texto, texto)


class RegistroTest(unittest.TestCase):
    """Candado 1: un solo registro de intervalos."""

    def test_relojes_son_las_claves_de_intervalo_de_por_defecto(self):
        self.assertEqual(umbrales.RELOJES,
                         tuple(k for k in umbrales.POR_DEFECTO
                               if k.endswith("_intervalo_s")))
        self.assertIn("kick_intervalo_s", umbrales.RELOJES)
        self.assertEqual(umbrales.POR_DEFECTO["kick_intervalo_s"], 300)

    def test_barrido_no_guarda_su_propia_copia_del_intervalo(self):
        fuente = str(script("barrido"))
        arbol = ast.parse(open(fuente, encoding="utf-8").read())
        nombres = {n.targets[0].id for n in ast.walk(arbol)
                   if isinstance(n, ast.Assign) and len(n.targets) == 1
                   and isinstance(n.targets[0], ast.Name)}
        self.assertNotIn("KICK_INTERVALO_S", nombres)
        self.assertNotIn("KICK_INTERVALO_S", open(fuente, encoding="utf-8").read())
        self.assertIn('POR_DEFECTO["kick_intervalo_s"]',
                      open(fuente, encoding="utf-8").read())

    def test_una_sola_clave_de_kick_en_todo_el_arbol(self):
        hallados = []
        for base in ("scripts", "adapters"):
            for raiz, _, archivos in os.walk(os.path.join(os.path.dirname(RAIZ), base)):
                if "tests" in raiz.split(os.sep):
                    continue
                for nombre in archivos:
                    if not nombre.endswith(".py"):
                        continue
                    ruta = os.path.join(raiz, nombre)
                    if os.path.abspath(ruta) == os.path.abspath(
                            os.path.join(RAIZ, "core/thresholds.py")):
                        continue
                    texto = open(ruta, encoding="utf-8").read()
                    if "KICK_INTERVALO_S =" in texto:
                        hallados.append(ruta)
        self.assertEqual(hallados, [])


@integracion
@lento("real `relay lanzables` binary: launchable readers have no unit double")
class TablaTest(Base):
    """Candados 2, 3 y 4: atraso, sin corridas y sin lecturas nuevas."""

    def test_reloj_atrasado_mas_de_dos_periodos_sale_rojo(self):
        self.escribir([self.fila("sweep", minutos=25)])
        r = self.reloj("barrido")
        self.assertGreater(r["atraso"], 2 * r["cada"])
        self.assertEqual(r["nivel"], "malo")
        self.sin_tabla()

    def test_reloj_atrasado_un_periodo_es_amarillo(self):
        self.escribir([self.fila("sweep", minutos=5)])
        r = self.reloj("barrido")
        self.assertGreater(r["atraso"], r["cada"])
        self.assertLessEqual(r["atraso"], 2 * r["cada"])
        self.assertEqual(r["nivel"], "regular")
        self.sin_tabla()

    def test_reloj_registrado_sin_corridas_no_se_oculta(self):
        self.escribir([])
        filas = {r["reloj"]: r for r in self.foto()["relojes"]}
        esperados = {c.removesuffix("_intervalo_s") for c in umbrales.RELOJES} | {"pulso"}
        self.assertEqual(set(filas), esperados)
        self.assertTrue(all(r["corridas"] is None for r in filas.values()))
        self.sin_tabla()

    def test_tabla_no_abre_archivos_ni_fuentes_nuevas(self):
        self.escribir([self.fila("sweep"), self.fila("tick"),
                       self.fila("despertar"), self.fila("pulso")])
        abrir = AbridorContado()
        estado = pulso.Pulso(self.gestion, ahora=AHORA, abrir=abrir)
        estado.foto()                       # drena los cursores una sola vez
        antes = abrir.aperturas
        filas = estado.relojes()            # la tabla sale de lo ya leído
        self.assertEqual(abrir.aperturas, antes)
        self.assertEqual(len(filas), len(umbrales.RELOJES) + 1)
        self.assertEqual(len(estado.cursores), 6)   # sin fuente nueva

    def test_las_vistas_no_dibujan_la_tabla_de_relojes(self):
        self.escribir([self.fila("sweep")])
        self.assertFalse(hasattr(panel, "render_relojes"))
        self.assertFalse(hasattr(panel, "_bloque_relojes"))
        self.sin_tabla()


@integracion
@lento("real `relay lanzables` binary: launchable readers have no unit double")
class TopeTest(Base):
    """Candado 5: CPU relativa y duplicación del intervalo siguiente."""

    def _pintada(self, cpu_pulso, cpu_resto):
        self.escribir([self.fila("pulso", minutos=5, cpu_ms=cpu_pulso),
                       self.fila("sweep", minutos=6, cpu_ms=cpu_resto)])
        estado = panel.Panel(self.gestion, cada=2.0, ahora=AHORA)
        return estado, estado.refresco()

    def test_pulso_sobre_el_tope_sale_rojo_y_duplica_el_intervalo(self):
        estado, foto = self._pintada(15, 100)
        r = next(r for r in foto["relojes"] if r["reloj"] == "pulso")
        self.assertAlmostEqual(r["fraccion"], 0.15)
        self.assertTrue(r["excedido"])
        self.assertEqual(r["nivel"], "malo")
        self.assertEqual(estado.factor, 2)
        self.assertEqual(foto["costo"]["cada_s"], 4.0)
        self.sin_tabla(foto)

    def test_pulso_bajo_el_tope_no_duplica(self):
        estado, foto = self._pintada(5, 100)
        r = next(r for r in foto["relojes"] if r["reloj"] == "pulso")
        self.assertFalse(r["excedido"])
        self.assertEqual(estado.factor, 1)
        self.assertEqual(foto["costo"]["cada_s"], 2.0)

    def test_pintada_usa_el_mismo_escritor_del_fondo(self):
        self.escribir([])
        self.assertIn("medir", inspect.signature(panel.Panel.__init__).parameters)
        estado = panel.Panel(self.gestion, cada=2.0, ahora=AHORA, medir=True)
        estado.refresco()
        with open(registros.ruta(self.gestion, "costo-fondo"), encoding="utf-8") as f:
            filas = [json.loads(linea) for linea in f if linea.strip()]
        self.assertEqual([f["tarea"] for f in filas], ["pulso"])
        self.assertIn("duracion_ms", filas[0])
        self.assertIn("cpu_ms", filas[0])


if __name__ == "__main__":
    unittest.main()
