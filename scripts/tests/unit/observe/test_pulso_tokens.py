"""PULSO-TOKENS: cinco candados, dobles, sin red ni procesos reales.

- rojo sin el fix: dos sesiones registradas con muestra previa, una pasada
  del fondo escribe 2 filas en `tokens.jsonl` y la segunda no escribe ninguna;
- el panel muestra el p50 de tokens por entrega y el % de caché, por modelo;
- un harness sin tokens sale CIEGO en las tres columnas y sin barra, nunca 0;
- dos muestras de una sesión PM con totales 100 y 160 escriben una fila con 60;
- el refresco sigue dentro del tope de 100 ms de la épica (`_cpu_ms`).

Enmienda del dueño: los devs salen de `metricas.jsonl` (con `harness` leído
como dato); PO/PM van a `tokens.jsonl` con una muestra cada 10 min y la
diferencia contra la anterior. El candado de doble pasada se aplica al
productor de muestras, que es el que escribe `tokens.jsonl` en la enmienda.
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
import core.session_archive as archivo_sesiones  # noqa: E402
import observe.observe_devs as observa_devs  # noqa: E402
import observe.panel as panel  # noqa: E402
import observe.pulse as pulso  # noqa: E402
import core.records as registros  # noqa: E402

AHORA = datetime.datetime(2026, 11, 26, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
CLAVES = ("entrada", "cache", "salida")


def _totales(entrada, cache=0, salida=0):
    return {"entrada": entrada, "cache": cache, "salida": salida}


class LectorFalso:
    """Puerto doble: totales por sesión, o None para el harness ciego."""

    def __init__(self, por_sesion):
        self.por_sesion = por_sesion
        self.lecturas = []

    def crear(self, nombre, root):
        return self

    def detalle_sesion(self, sid):
        self.lecturas.append(sid)
        totales = self.por_sesion.get(sid)
        return {"totales": totales} if totales is not None else None


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.inbox = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.inbox, ".lanzar"))
        self.ts = AHORA.timestamp()

    def iso(self, minutos):
        t = self.ts - minutos * 60
        return datetime.datetime.fromtimestamp(
            t, AHORA.tzinfo).isoformat(timespec="seconds")

    def escribir(self, nombre, filas):
        ruta = registros.ruta(self.gestion, nombre)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def registros(self):
        ruta = registros.ruta(self.gestion, "tokens")
        if not os.path.isfile(ruta):
            return []
        with open(ruta, encoding="utf-8") as f:
            return [json.loads(x) for x in f if x.strip()]

    def sesiones(self, registro):
        with open(os.path.join(self.inbox, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump(registro, f)

    def muestras(self, estado):
        with open(observa_devs.ruta_muestras(self.gestion), "w",
                  encoding="utf-8") as f:
            json.dump(estado, f)

    def foto(self):
        return panel.Panel(self.gestion, ahora=AHORA).refresco()


class ProductorTest(Base):
    """Candados 1 y 4: una fila por muestra, diferencia correcta, sin duplicar."""

    def test_rojo_sin_fix_doble_pasada_escribe_una_sola_vez(self):
        self.sesiones({
            "PO": {"harness": "h-po", "id": "ses-po"},
            "PM-calidad": {"harness": "h-pm", "id": "ses-pm"},
        })
        self.muestras({
            "ses-po": {"ts": self.ts - 1200, "totales": _totales(100)},
            "ses-pm": {"ts": self.ts - 1200, "totales": _totales(200)},
        })
        lector = LectorFalso({"ses-po": _totales(110), "ses-pm": _totales(215)})
        primeras = observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA, crear_lector=lector.crear)
        self.assertEqual(len(primeras), 2)
        self.assertEqual(len(self.registros()), 2)
        segundas = observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA, crear_lector=lector.crear)
        self.assertEqual(segundas, [])
        self.assertEqual(len(self.registros()), 2)
        self.assertEqual(len(lector.lecturas), 2, "la segunda pasada no releyó")

    def test_dos_muestras_100_y_160_escriben_una_fila_con_60(self):
        self.sesiones({"PM-x": {"harness": "h", "id": "ses-x"}})
        lector = LectorFalso({"ses-x": _totales(100)})
        self.assertEqual(observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA, crear_lector=lector.crear), [])
        self.assertEqual(self.registros(), [])
        lector.por_sesion["ses-x"] = _totales(160)
        mas_tarde = AHORA + datetime.timedelta(minutes=11)
        filas = observa_devs.muestrear_tokens(
            self.gestion, ahora=mas_tarde, crear_lector=lector.crear)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["tokens"], _totales(60))
        self.assertEqual(filas[0]["rol"], "pm")
        self.assertEqual(filas[0]["buzon"], "PM-x")
        self.assertEqual(filas[0]["harness"], "h")
        self.assertEqual(self.registros()[0]["tokens"], _totales(60))

    def test_harness_sin_totales_escribe_null_nunca_cero(self):
        self.sesiones({"PM-ciego": {"harness": "sin-lector", "id": "ses-c"}})
        self.muestras({"ses-c": {"ts": self.ts - 1200,
                                 "totales": _totales(100)}})
        filas = observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA,
            crear_lector=LectorFalso({"ses-c": None}).crear)
        self.assertEqual(len(filas), 1)
        self.assertIsNone(filas[0]["tokens"])
        self.assertIsNone(self.registros()[0]["tokens"])
        self.assertNotIn('"tokens": 0', json.dumps(self.registros()))

    def test_intervalo_de_10_minutos_se_respeta(self):
        self.sesiones({"PM-x": {"harness": "h", "id": "ses-x"}})
        lector = LectorFalso({"ses-x": _totales(100)})
        observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA, crear_lector=lector.crear)
        lector.por_sesion["ses-x"] = _totales(160)
        sin_cadencia = observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA + datetime.timedelta(minutes=9),
            crear_lector=lector.crear)
        self.assertEqual(sin_cadencia, [])

    def test_lectura_de_un_pedido_es_punto_unico_y_honesto(self):
        self.assertIsNone(observa_devs.totales_sesion(
            LectorFalso({"s": None}), "s"))
        self.assertEqual(observa_devs.totales_sesion(
            LectorFalso({"s": _totales(7, 8, 9)}), "s"), _totales(7, 8, 9))

    def test_la_fila_de_metricas_lleva_harness_leido_como_dato(self):
        ruta = os.path.join(self.inbox, ".lanzar", "log")
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(json.dumps({"id": "p", "session": "ses-d", "pm": "PM-x",
                                "harness": "h-dev", "ticket": "T-1"}) + "\n")
        datos = {"id": "ses-d", "rol": "dev", "sesion": {
            "id": "ses-d", "time_created": self.ts * 1000,
            "time_updated": (self.ts + 60) * 1000, "model": "m",
            "tokens_input": 10, "tokens_cache_read": 20, "tokens_output": 5,
        }, "mensajes": []}
        fila = archivo_sesiones.metricas(datos, self.gestion)
        self.assertEqual(fila["harness"], "h-dev")
        self.assertIn("harness", archivo_sesiones.CAMPOS)


class PanelTest(Base):
    """Candados 2, 3 y 5: p50/caché por modelo, CIEGO y tope de CPU."""

    defDevs = [
        {"inicio": "2026-11-26T15:59:00-03:00", "rol": "dev",
         "gen_ai.request.model": "modelo-a", "harness": "h",
         "buzon": "PM-x", "duracion_s": 60,
         "gen_ai.usage.input_tokens": 100,
         "gen_ai.usage.cache_read.input_tokens": 50,
         "gen_ai.usage.output_tokens": 10},
        {"inicio": "2026-11-26T15:30:00-03:00", "rol": "dev",
         "gen_ai.request.model": "modelo-a", "harness": "h",
         "buzon": "PM-x", "duracion_s": 90,
         "gen_ai.usage.input_tokens": 300,
         "gen_ai.usage.cache_read.input_tokens": 150,
         "gen_ai.usage.output_tokens": 30},
    ]

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_panel_muestra_p50_y_porcentaje_cache_por_modelo(self):
        self.escribir("metricas", self.defDevs)
        foto = self.foto()
        devs = foto["tokens"]["devs"]["hoy"]
        # Totales por entrega: 160 y 480 -> p50 320; caché 200/600 = 33 %.
        self.assertEqual(devs["tok_p50"], 320)
        self.assertEqual(devs["cache_pct"], 33)
        self.assertEqual(devs["por_modelo"]["modelo-a"]["tok_p50"], 320)
        self.assertEqual(devs["por_modelo"]["modelo-a"]["cache_pct"], 33)
        texto = panel.render(foto, 120)
        self.assertIn("tok/entr.", texto)
        self.assertIn("caché", texto)
        self.assertIn("320", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: el panel se decide en Rust (RUST-80)")
    def test_harness_sin_tokens_sale_ciego_sin_barra(self):
        fila = {"rol": "pm", "buzon": "PM-x", "harness": "sin-lector",
                "modelo": None, "n": 1,
                "1h": {"tokens": None, "cache_pct": None},
                "hoy": {"tokens": None, "cache_pct": None},
                "ciego": True}
        texto = "\n".join(panel._bloque_roles(
            {"roles": [{"nombre": "app", "filas": [fila]}]}, 120))
        fila_pm = next(x for x in texto.splitlines() if "PM+" in x)
        # Render compacto: el bucket del rol dice ciego en 1h/hoy/caché, sin barra;
        # el harness ya no se imprime en la fila agregada.
        self.assertNotIn("sin-lector", texto)
        self.assertEqual(fila_pm.count("ciego"), 3)
        self.assertNotIn("█", texto)
        self.assertNotIn("░", texto)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_roles_toman_harness_y_modelo_de_la_fila(self):
        self.escribir("metricas", self.defDevs)
        self.sesiones({"PO": {"harness": "h-po", "id": "ses-po"}})
        self.muestras({"ses-po": {"ts": self.ts - 1200,
                                  "totales": _totales(100)}})
        observa_devs.muestrear_tokens(
            self.gestion, ahora=AHORA,
            crear_lector=LectorFalso({"ses-po": _totales(160)}).crear)
        self.escribir("metricas", self.defDevs)
        foto = self.foto()
        filas = foto["tokens"]["roles"]
        nombres = {(f["rol"], f["harness"]) for f in filas}
        self.assertIn(("dev", "h"), nombres)
        self.assertIn(("po", "h-po"), nombres)
        self.assertEqual(next(f for f in filas if f["rol"] == "po")
                         ["hoy"]["tokens"], 60)
        roles = {"roles": [{"nombre": "app", "filas": filas}]}
        # El bucket PO agregado muestra «—»; harness y modelo pasan a las filas
        # de detalle al expandir (PO: h-po · —; DEV: h · modelo-a).
        detalle_po = "\n".join(panel._bloque_roles(roles, 120, abierta=0))
        detalle_dev = "\n".join(panel._bloque_roles(roles, 120, abierta=2))
        self.assertIn("h-po", detalle_po)
        self.assertIn("modelo-a", detalle_dev)

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_costo_del_refresco_dentro_del_tope_y_sin_lecturas_nuevas(self):
        self.escribir("metricas", self.defDevs)
        estado = panel.Panel(self.gestion, ahora=AHORA)
        primera = estado.refresco()
        self.assertLess(primera["costo"]["cpu_ms"], 100)
        for i in range(5):
            figura = estado.refresco(AHORA + datetime.timedelta(seconds=i + 1))
            self.assertEqual(figura["costo"]["bytes"], 0, f"refresco {i + 1}")

    @integracion
    @worktree_fixture.lento("binario relay real: la planificación de lanzables corre en Rust (RUST-52)")
    def test_foto_conserva_su_esquema_y_la_fuente_es_incremental(self):
        self.escribir("metricas", self.defDevs)
        pulso_base = pulso.foto(self.gestion, ahora=AHORA)
        self.assertNotIn("tokens", pulso_base)
        self.assertIn("tokens", self.foto())


if __name__ == "__main__":
    unittest.main()
