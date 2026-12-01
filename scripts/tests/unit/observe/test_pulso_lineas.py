"""PULSO-LINEAS: qué lanza, mergea y gasta cada PM, fusionado con ROLES.

Candados (dobles, sin red, sin CLI real y sin sesión):

- un PM sin sesiones cerradas en la ventana tiene `tok_devs` None y la vista
  dice `—`, nunca 0;
- un PM sin muestra en `tokens.jsonl` tiene `tok_pm` None y la vista dice
  `ciego`;
- el nombre del PM y su harness llegan como dato: `panel.py` no contiene
  ningún nombre de buzón;
- lanz, relanz y merges se cuentan por PM desde los registros ya drenados.

Ejecutar: `cd scripts && python3 -m unittest tests.test_pulso_lineas`.
"""
import datetime
import json
import os
import re
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ROOT = os.path.normpath(os.path.join(HERE, "..", ".."))
import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
import observe.pulse as pulso        # noqa: E402
import core.records as registros    # noqa: E402

AHORA = datetime.datetime(2026, 11, 26, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))
PLANO = estilo.Modo(color=False, unicode=True)


def iso(minutos):
    t = AHORA.timestamp() - minutos * 60
    return datetime.datetime.fromtimestamp(t, AHORA.tzinfo).isoformat(timespec="seconds")


def token_fila(buzon, harness, entrada=100, cache=20, salida=30, minutos=5):
    return {"ts": iso(minutos), "rol": "pm", "buzon": buzon, "harness": harness,
            "modelo": "modelo-pm", "tokens": {"entrada": entrada, "cache": cache,
                                              "salida": salida}}


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))

    def escribir(self, nombre, filas):
        ruta = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def escribir_lineas(self, nombre, lineas):
        ruta = registros.ruta(self.gestion, nombre)
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("\n".join(lineas) + "\n")

    def lanzamiento(self, id_, pm, ticket, minutos, retry=0):
        return {"id": id_, "pm": pm, "ticket": ticket, "session": "ses-" + id_,
                "harness": "h-" + pm, "ts": iso(minutos), "retry": retry}

    def sesion_dev(self, buzon, minutos=6, modelo="modelo-dev"):
        return {"inicio": iso(minutos), "rol": "dev", "buzon": buzon,
                "harness": "h-dev", "gen_ai.request.model": modelo,
                "gen_ai.usage.input_tokens": 100,
                "gen_ai.usage.cache_read.input_tokens": 20,
                "gen_ai.usage.output_tokens": 30, "duracion_s": 60}

    def merge(self, ticket, pr, minutos):
        return {"inicio": iso(minutos), "etapa": "mergear-total",
                "resultado": "ok", "ticket": ticket, "pr": pr}

    def wake(self, pm, minutos):
        return f"{iso(minutos).replace('T', ' ')} -0300 {pm} woke ses for {pm}"

    def fixtures(self):
        # Tres PM con datos distintos: uno completo, uno sin tokens.jsonl y
        # otro sin sesiones cerradas. Los nombres son inventados y viajan como
        # dato en los registros, nunca como literal en el productor ni en la
        # vista.
        self.escribir("gates", [self.merge("T-1", 1, 10)])
        self.escribir("metricas", [self.sesion_dev("PM-alfa"),
                                   self.sesion_dev("PM-beta", minutos=7)])
        self.escribir("tokens", [token_fila("PM-alfa", "h-alfa", 100, 20, 30),
                                 token_fila("PM-gamma", "h-gamma", 200, 40, 60)])
        ruta_log = os.path.join(self.gestion, "inbox", ".lanzar", "log")
        with open(ruta_log, "w", encoding="utf-8") as f:
            for e in (self.lanzamiento("a1", "PM-alfa", "T-1", 20),
                      self.lanzamiento("a2", "PM-alfa", "T-2", 30, retry=2),
                      self.lanzamiento("a3", "PM-alfa", "VIEJO", 120),
                      self.lanzamiento("b1", "PM-beta", "T-3", 40),
                      self.lanzamiento("g1", "PM-gamma", "T-4", 50)):
                f.write(json.dumps(e, ensure_ascii=False) + "\n")
        self.escribir_lineas("wakes", [self.wake("PM-alfa", 3),
                                       self.wake("PM-beta", 4),
                                       self.wake("PM-gamma", 5)])

    def lineas(self, estado=None):
        p = estado or pulso.Pulso(self.gestion, ahora=AHORA)
        p.foto()
        metodo = getattr(p, "lineas", None)
        self.assertTrue(callable(metodo))
        return metodo()

    def por_pm(self, datos, ventana="hoy"):
        return {f["pm"]: f for f in datos[ventana]}


class DatosTest(Base):
    def test_sin_sesiones_cerradas_es_none_nunca_cero(self):
        self.fixtures()
        filas = self.por_pm(self.lineas())
        self.assertIsNone(filas["PM-gamma"]["tok_devs"])
        self.assertEqual(filas["PM-alfa"]["tok_devs"], 150)

    def test_sin_muestra_en_tokens_es_none_en_tok_pm(self):
        self.fixtures()
        filas = self.por_pm(self.lineas())
        self.assertIsNone(filas["PM-beta"]["tok_pm"])
        self.assertEqual(filas["PM-alfa"]["tok_pm"], 150)   # 100 + 20 + 30
        self.assertEqual(filas["PM-gamma"]["tok_pm"], 300)  # 200 + 40 + 60

    def test_lanz_relanz_y_merges_por_pm(self):
        self.fixtures()
        filas = self.por_pm(self.lineas())
        self.assertEqual(filas["PM-alfa"]["lanz"], 3)
        self.assertEqual(filas["PM-alfa"]["relanz"], 1)
        self.assertEqual(filas["PM-alfa"]["merges"], 1)
        self.assertEqual(filas["PM-alfa"]["tok_por_merge"], 150)
        self.assertEqual(filas["PM-beta"]["lanz"], 1)
        self.assertEqual(filas["PM-beta"]["merges"], 0)

    def test_ventana_1h_excluye_lanzamiento_viejo(self):
        self.fixtures()
        u, h = self.por_pm(self.lineas(), "1h"), self.por_pm(self.lineas(), "hoy")
        self.assertEqual(u["PM-alfa"]["lanz"], 2)
        self.assertEqual(h["PM-alfa"]["lanz"], 3)
        self.assertEqual(u["PM-alfa"]["merges"], 1)
        self.assertEqual(u["PM-alfa"]["tok_devs"], 150)

    def test_nombre_y_harness_llegan_como_dato(self):
        self.fixtures()
        filas = self.por_pm(self.lineas())
        self.assertEqual(filas["PM-alfa"]["pm"], "PM-alfa")
        self.assertEqual(filas["PM-alfa"]["harness"], "h-alfa")
        self.assertEqual(filas["PM-gamma"]["harness"], "h-gamma")
        self.assertIsNone(filas["PM-beta"]["harness"])

    def test_cobertura_tokens_ciego_sin_registro(self):
        self.fixtures()
        os.remove(registros.ruta(self.gestion, "tokens"))
        datos = self.lineas()
        self.assertTrue(datos["cobertura"]["tokens"]["ciego"])
        self.assertEqual(datos["cobertura"]["tokens"]["registro"], "tokens")
        self.assertTrue(all(f["tok_pm"] is None for f in datos["hoy"]))

    def test_lineas_es_enriquecimiento_y_foto_no_cambia(self):
        self.fixtures()
        self.assertNotIn("lineas", pulso.foto(self.gestion, ahora=AHORA))
        self.assertIn("lineas", panel.Panel(self.gestion, ahora=AHORA).refresco())


class VistaTest(Base):
    def fixtures_vista(self):
        self.fixtures()
        self.datos = self.lineas()
        return {"maquina": None, "proyectos": [], "roles": [], "lineas": self.datos}

    def fila_render(self, pm):
        texto = "\n".join(panel._bloque_lineas(self.fixtures_vista(), 120, PLANO))
        return next(x for x in texto.splitlines() if x.strip().startswith(pm))

    def test_sin_sesiones_muestra_guion_en_tok_devs(self):
        self.fixtures_vista()
        fila = self.fila_render("PM-gamma")
        self.assertIn("—", fila)
        self.assertNotIn("ciego", fila)

    def test_sin_muestra_muestra_ciego_en_tok_pm(self):
        self.fixtures_vista()
        self.assertIn("ciego", self.fila_render("PM-beta"))
        self.assertNotIn("ciego", self.fila_render("PM-alfa"))

    def test_nombres_de_buzon_vienen_de_los_datos(self):
        self.fixtures_vista()
        texto = "\n".join(panel._bloque_lineas(self.fixtures_vista(), 120, PLANO))
        for pm in ("PM-alfa", "PM-beta", "PM-gamma"):
            self.assertIn(pm, texto)

    def test_ninguna_linea_pasa_del_ancho(self):
        self.fixtures_vista()
        for ancho in (60, 80, 120):
            for x in panel._bloque_lineas(self.fixtures_vista(), ancho, PLANO):
                self.assertLessEqual(estilo.ancho_visible(x), ancho)

    def test_sin_datos_no_anade_nada(self):
        self.assertEqual(panel._bloque_lineas({}, 120, PLANO), [])

    def test_panel_no_tiene_nombres_de_buzon(self):
        fuente = os.path.join(HERE, "..", "observe/panel.py")
        with open(fuente, encoding="utf-8") as f:
            codigo = f.read()
        self.assertIsNone(re.search(r"PM-[A-Za-z]", codigo), "nombre de buzón en panel.py")
        for nombre in ("ejecutable", "calidad", "urgencias", "PM-alfa", "PM-beta"):
            self.assertNotIn(nombre, codigo)
        self.assertIn('f["pm"]', codigo)  # el PM se lee del dato


if __name__ == "__main__":
    unittest.main()
