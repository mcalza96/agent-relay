"""TOKENS-API-PRECIOS: tarifas con fuente y modelo de sesión en las filas PM+.

Dobles: registros en un temporal y `Pulso(sesiones=False)`; sin red, sin CLI y
sin sesiones reales. Cada criterio del ticket se comprueba con una aserción.
"""
import datetime
import json
import os
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.panel as panel            # noqa: E402
import core.records as registros         # noqa: E402
from core import receipt_contract as contrato  # noqa: E402

REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
AHORA = datetime.datetime(2026, 12, 3, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
# Fuente: captura del dueño 2026-12-03 en https://opencode.ai/console/go#pricing
# y https://www.anthropic.com/pricing. Clave = id que registra la sesión.
FUENTES = {
    "hy4-flash": {"entrada": 0.07, "cache": 0.003, "salida": 0.281},
    "muse-spark-1.3-contributor": {"entrada": 0.10, "cache": 0.002, "salida": 0.20},
    "claude-opus-5-5": {"entrada": 4.0, "cache": 0.20, "salida": 20.0},
}


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        # La foto lee la MISMA tabla versionada que se audita en el primer test.
        self.config(contrato.precios(REPO))

    def iso(self, minutos):
        t = AHORA.timestamp() - minutos * 60
        return datetime.datetime.fromtimestamp(
            t, AHORA.tzinfo).isoformat(timespec="seconds")

    def config(self, tabla):
        carpeta = os.path.join(self.gestion, ".agent-relay")
        os.makedirs(carpeta, exist_ok=True)
        lineas = []
        for modelo, tarifa in tabla.items():
            lineas.append(f'[precios."{modelo}"]')
            lineas += [f"{c} = {tarifa[c]}" for c in ("entrada", "cache", "salida")]
        with open(os.path.join(carpeta, "proyecto.toml"), "w",
                  encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def escribir(self, nombre, filas):
        with open(registros.ruta(self.gestion, nombre), "w",
                  encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def foto(self):
        # Panel simple: Pulso(sesiones=False), sin abrir sesiones reales.
        return panel.Panel(self.gestion, ahora=AHORA).refresco()

    def filas(self):
        return self.foto()["tokens"]["roles"]

    @staticmethod
    def fila_tokens(rol, modelo, buzon, **extra):
        return {"ts": AHORA.isoformat(timespec="seconds"), "rol": rol,
                "buzon": buzon, "harness": "h", "modelo": modelo,
                "tokens": {"entrada": 1_000_000, "cache": 10_000_000,
                           "salida": 1_000_000}, **extra}

    @staticmethod
    def fila_metrica_pm(sid, modelo):
        return {"inicio": AHORA.isoformat(timespec="seconds"), "duracion_s": 60,
                "rol": "pm", "buzon": "PM-ejecutable", "harness": "opencode",
                "gen_ai.conversation.id": sid, "gen_ai.request.model": modelo,
                "gen_ai.usage.input_tokens": 1_000_000,
                "gen_ai.usage.cache_read.input_tokens": 10_000_000,
                "gen_ai.usage.output_tokens": 1_000_000}


class PreciosTest(Base):
    def test_tabla_versionada_tiene_solo_modelos_con_fuente(self):
        tabla = contrato.precios(REPO)
        for modelo, tarifa in FUENTES.items():
            self.assertIn(modelo, tabla)
            self.assertEqual(tabla[modelo], tarifa)
        # Sin fuente, fuera de la tabla: la fila se queda CIEGO, nunca $0.
        self.assertNotIn("hy4-preview", tabla)

    @integracion
    @worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
    def test_filas_con_tarifa_muestran_usd_y_la_sin_fuente_sigue_ciego(self):
        self.escribir("tokens", [
            self.fila_tokens("dev", "hy4-flash", None),
            self.fila_tokens("po", "claude-opus-5-5", "PO-x"),
            self.fila_tokens("pm", "modelo-sin-fuente", "PM-x"),
        ])
        filas = {(f["rol"], f["modelo"]): f for f in self.filas()}
        self.assertEqual(filas[("dev", "hy4-flash")]["hoy"]["costo_usd"], 0.381)
        self.assertEqual(filas[("po", "claude-opus-5-5")]["hoy"]["costo_usd"], 26.0)
        self.assertIsNone(filas[("pm", "modelo-sin-fuente")]["hoy"]["costo_usd"])
        texto = "\n".join(panel._bloque_roles(
            {"roles": [{"nombre": "app", "filas": list(filas.values())}]}, 120))
        fila_pm = next(x for x in texto.splitlines() if "PM+" in x)
        self.assertIn("$26", texto)
        self.assertIn("CIEGO", fila_pm)
        self.assertNotIn("$0", fila_pm)


class ModeloPmTest(Base):
    @integracion
    @worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
    def test_fila_pm_toma_el_modelo_de_la_sesion_y_no_dice_guion(self):
        sid = "ses-pm-modelo"
        self.escribir("metricas", [self.fila_metrica_pm(
            sid, "muse-spark-1.3-contributor")])
        self.escribir("tokens", [self.fila_tokens(
            "pm", None, "PM-ejecutable", sesion=sid)])
        fila = next(f for f in self.filas() if f["rol"] == "pm")
        self.assertEqual(fila["modelo"], "muse-spark-1.3-contributor")
        self.assertEqual(fila["hoy"]["costo_usd"], 0.32)
        texto = "\n".join(panel._bloque_roles(
            {"roles": [{"nombre": "app", "filas": [fila]}]}, 120))
        fila_pm = next(x for x in texto.splitlines() if "PM+" in x)
        self.assertIn("muse-spark-1.3-contributor", fila_pm)
        self.assertNotIn("—", fila_pm)

    @integracion
    @worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
    def test_modelo_pm_no_mezcla_sus_tokens_con_los_devs(self):
        sid = "ses-pm-modelo"
        self.escribir("metricas", [self.fila_metrica_pm(
            sid, "muse-spark-1.3-contributor")])
        self.assertIsNone(self.foto()["tokens"]["devs"]["hoy"]["total"])


if __name__ == "__main__":
    unittest.main()
