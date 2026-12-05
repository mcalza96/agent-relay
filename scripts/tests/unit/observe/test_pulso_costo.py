"""PULSO-COSTO: costo en USD por rol con la tarifa de cada modelo.

Candados del ticket, dobles (sin red, sin CLI real y sin sesión):

- 1M/10M/1M con tarifas en un `proyecto.toml` temporal da 0,381 y 26;
- un modelo sin tarifa, o sin modelo, sale `None` y el panel dice CIEGO,
  nunca `$0`; un grupo con una fila CIEGO suma CIEGO;
- `_resumen_tokens` entrega `entrada`, `cache` y `salida`;
- `costo_usd` entra en el JSON bajo `esquema: 1` sin tocar lo existente;
- `panel.py` no contiene tarifas ni nombres de modelo.

Ejecutar: `cd scripts && python3 -m unittest tests.test_pulso_costo`.
"""
import datetime
import json
import os
import sys
import tempfile
import unittest
import worktree_fixture  # noqa: E402  # RUST-52
from integracion import integracion  # noqa: E402  # RUST-52

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.panel as panel       # noqa: E402
import observe.pulse as pulso       # noqa: E402
import core.records as registros   # noqa: E402
from core import receipt_contract as contrato  # noqa: E402

AHORA = datetime.datetime(2026, 11, 26, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
TARIFAS = """[precios.hy4-flash-free]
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

    def iso(self, minutos):
        t = AHORA.timestamp() - minutos * 60
        return datetime.datetime.fromtimestamp(
            t, AHORA.tzinfo).isoformat(timespec="seconds")

    def config(self, texto):
        carpeta = os.path.join(self.gestion, ".agent-relay")
        os.makedirs(carpeta, exist_ok=True)
        with open(os.path.join(carpeta, "proyecto.toml"), "w",
                  encoding="utf-8") as f:
            f.write(texto)

    def eventos(self, filas):
        ruta = registros.ruta(self.gestion, "tokens")
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    @staticmethod
    def fila(rol, modelo, buzon, entrada=1_000_000, cache=10_000_000,
             salida=1_000_000, minutos=1):
        return {"ts": AHORA.isoformat(timespec="seconds"),
                "rol": rol, "buzon": buzon, "harness": "h", "modelo": modelo,
                "tokens": {"entrada": entrada, "cache": cache, "salida": salida}}

    def foto(self):
        return panel.Panel(self.gestion, ahora=AHORA).refresco()


class CostoTest(Base):
    def test_resumen_entrega_los_tres_sumandos(self):
        r = pulso._resumen_tokens([(1_000_000, 10_000_000, 1_000_000)])
        self.assertEqual((r["entrada"], r["cache"], r["salida"]),
                         (1_000_000, 10_000_000, 1_000_000))
        vacio = pulso._resumen_tokens([])
        self.assertIsNone(vacio["entrada"])
        self.assertIsNone(vacio["cache"])
        self.assertIsNone(vacio["salida"])

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_tarifas_rojo_sin_fix_0381_y_26(self):
        """Rojo sin el fix: no existía `costo_usd` bajo `roles`."""
        self.config(TARIFAS)
        self.eventos([
            self.fila("dev", "hy4-flash-free", None),
            self.fila("po", "claude-opus-5-5", "PO-x"),
        ])
        filas = {(f["rol"], f["modelo"]): f
                 for f in self.foto()["tokens"]["roles"]}
        self.assertEqual(filas[("dev", "hy4-flash-free")]["1h"]["costo_usd"], 0.381)
        self.assertEqual(filas[("dev", "hy4-flash-free")]["hoy"]["costo_usd"], 0.381)
        self.assertEqual(filas[("po", "claude-opus-5-5")]["hoy"]["costo_usd"], 26)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_sin_tarifa_o_sin_modelo_es_none_y_ciego(self):
        self.eventos([
            self.fila("pm", "modelo-sin-tarifa", "PM-x"),
            self.fila("po", None, "PO-x"),
        ])
        foto = self.foto()
        for fila in foto["tokens"]["roles"]:
            self.assertIsNone(fila["1h"]["costo_usd"])
            self.assertIsNone(fila["hoy"]["costo_usd"])
        texto = panel.render(foto, 120)
        self.assertIn("CIEGO", texto)
        self.assertNotIn("$0", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_grupo_con_fila_ciego_suma_ciego(self):
        self.config(TARIFAS)
        self.eventos([
            self.fila("po", "claude-opus-5-5", "PO-x"),
            self.fila("pm", "modelo-sin-tarifa", "PM-x"),
        ])
        texto = "\n".join(panel._bloque_roles(
            {"roles": [{"nombre": "app", "filas": self.foto()["tokens"]["roles"]}]},
            120))
        fila_po = next(x for x in texto.splitlines() if "PO+" in x)
        fila_pm = next(x for x in texto.splitlines() if "PM+" in x)
        self.assertIn("$26", fila_po)
        self.assertIn("CIEGO", fila_pm)
        self.assertNotIn("$0", fila_pm)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_json_nuevo_campo_bajo_esquema_1(self):
        self.config(TARIFAS)
        self.eventos([self.fila("dev", "hy4-flash-free", None)])
        foto = self.foto()
        linea = json.dumps(foto, ensure_ascii=False)
        doc = json.loads(linea)
        self.assertEqual(doc["esquema"], 1)
        fila = doc["tokens"]["roles"][0]
        self.assertEqual(fila["hoy"]["costo_usd"], 0.381)
        self.assertEqual(fila["hoy"]["tokens"], 12_000_000)
        self.assertEqual(fila["hoy"]["cache_pct"], 91)

    def test_contrato_conoce_la_clave_opcional_y_la_lee(self):
        self.assertIn("precios", contrato.CLAVES)
        self.config(TARIFAS)
        self.assertEqual(contrato.precios(self.gestion)["hy4-flash-free"]["salida"], 0.281)
        self.assertEqual(contrato.precios(os.path.join(self.tmp.name, "sin-config")), {})


class EstaticoTest(unittest.TestCase):
    def test_panel_sin_tarifas_ni_nombres_de_modelo(self):
        fuente = os.path.join(HERE, "..", "observe/panel.py")
        with open(fuente, encoding="utf-8") as f:
            codigo = f.read()
        for literal in ("hy4-flash-free", "claude-opus-5-5", "0.070", "0,070",
                        "0.281", "0,281", "precios"):
            self.assertNotIn(literal, codigo, literal)


if __name__ == "__main__":
    unittest.main()
