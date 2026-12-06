"""PANEL-USD-MES: «USD mes» junto a «USD hoy», por rol y total, a valor de API.

Dobles: registros en un temporal y `Panel(..., ahora=AHORA)`, sin red, sin CLI
y sin sesiones reales. Cada criterio del ticket se comprueba con una aserción
que falla en la base (sin `mes` en las filas ni columna «USD mes»).
"""
import datetime
import json
import os
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.panel as panel       # noqa: E402
import core.records as registros    # noqa: E402

AHORA = datetime.datetime(2026, 12, 4, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
TARIFAS = """[precios.hy4-flash]
entrada = 0.070
cache = 0.003
salida = 0.281

[precios.claude-opus-5-5]
entrada = 4.0
cache = 0.20
salida = 20.0
"""


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        self.config(TARIFAS)

    def config(self, texto):
        carpeta = os.path.join(self.gestion, ".agent-relay")
        os.makedirs(carpeta, exist_ok=True)
        with open(os.path.join(carpeta, "proyecto.toml"), "w",
                  encoding="utf-8") as f:
            f.write(texto)

    def iso(self, dia, mes):
        return datetime.datetime(2026, mes, dia, 10, 0, 0,
                                 tzinfo=AHORA.tzinfo).isoformat(timespec="seconds")

    def fila(self, rol, modelo, buzon, dia, mes):
        return {"ts": self.iso(dia, mes), "rol": rol, "buzon": buzon,
                "harness": "h", "modelo": modelo,
                "tokens": {"entrada": 1_000_000, "cache": 10_000_000,
                           "salida": 1_000_000}}

    def escribir(self, filas, nombre="tokens"):
        ruta = registros.ruta(self.gestion, nombre)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def metrica_dev(self, dia, mes, modelo="hy4-flash"):
        return {"inicio": self.iso(dia, mes), "duracion_s": 60, "rol": "dev",
                "buzon": None, "harness": "h", "gen_ai.request.model": modelo,
                "gen_ai.usage.input_tokens": 1_000_000,
                "gen_ai.usage.cache_read.input_tokens": 10_000_000,
                "gen_ai.usage.output_tokens": 1_000_000}

    def foto(self):
        return panel.Panel(self.gestion, ahora=AHORA).refresco()

    def vista(self, foto):
        return "\n".join(panel._bloque_roles(
            {"roles": [{"nombre": "app", "filas": foto["tokens"]["roles"]}],
             "mes": foto["tokens"]["mes"]}, 120))


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class MesConTarifaTest(Base):
    def test_usd_mes_suma_el_mes_con_la_misma_tarifa_que_usd_hoy(self):
        # Muestras de diciembre: entran en «mes», no en la ventana «hoy».
        self.escribir([self.fila("pm", "claude-opus-5-5", "PM-x", 3, 12)])
        self.escribir([self.metrica_dev(3, 12)], "metricas")  # dev: misma tarifa
        foto = self.foto()
        filas = {(f["rol"], f["modelo"]): f for f in foto["tokens"]["roles"]}
        self.assertIn(("pm", "claude-opus-5-5"), filas)
        self.assertIn("mes", filas[("dev", "hy4-flash")])
        self.assertIsNone(filas[("pm", "claude-opus-5-5")]["hoy"]["costo_usd"])
        self.assertEqual(filas[("dev", "hy4-flash")]["mes"]["costo_usd"], 0.381)
        self.assertEqual(filas[("pm", "claude-opus-5-5")]["mes"]["costo_usd"], 26.0)
        texto = self.vista(foto)
        self.assertIn("USD mes", texto)
        fila_pm = next(x for x in texto.splitlines() if "PM+" in x)
        self.assertTrue(fila_pm.rstrip().endswith("$26"),
                        fila_pm)  # «USD hoy» está ciego; el $26 sale de «USD mes»


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class MuestraCiegaTest(Base):
    def test_muestra_sin_modelo_o_sin_precio_es_ciego_y_el_total_cuenta_tokens(self):
        self.escribir([self.fila("pm", None, "PM-x", 3, 12),
                       self.fila("po", "modelo-sin-fuente", "PO-x", 3, 12)])
        foto = self.foto()
        self.assertTrue(foto["tokens"]["roles"])
        for fila in foto["tokens"]["roles"]:
            self.assertIn("mes", fila)
            self.assertIsNone(fila["mes"]["costo_usd"])
            self.assertEqual(fila["mes"]["ciego_tokens"], 12_000_000)
        texto = self.vista(foto)
        fila_pm = next(x for x in texto.splitlines() if "PM+" in x)
        self.assertIn("CIEGO", fila_pm)
        self.assertNotIn("$0", fila_pm)
        self.assertIn("24000000 tokens ciegos", texto)  # el TOTAL, nunca 0


@integracion
@worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
class MesParcialTest(Base):
    def test_registro_que_no_cubre_el_mes_anterior_lo_marca_parcial(self):
        self.escribir([self.fila("po", "claude-opus-5-5", "PO-x", 26, 11)])
        foto = self.foto()
        self.assertIn("mes", foto["tokens"])
        self.assertTrue(foto["tokens"]["mes"]["anterior"]["parcial"])
        self.assertEqual(foto["tokens"]["roles"][0]["anterior"]["costo_usd"], 26.0)
        self.assertIn("USD mes anterior $26 (parcial)", self.vista(foto))


if __name__ == "__main__":
    unittest.main()
