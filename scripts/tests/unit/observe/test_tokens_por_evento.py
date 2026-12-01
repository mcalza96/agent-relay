"""PANEL-TOKENS R6: el despertar del rol es el evento que muestrea PO/PM.

Criterio 3 con la enmienda M-2666: un despertar escribe una fila en
`tokens.jsonl` con el lector doble; dos despertars dentro del tope escriben
una sola vez. Sin el fix el despertar no muestrea y no aparece ninguna fila:
falla la aserción, no el import ni una excepción. El tope se lee de `umbrales`.
"""
import ast
import datetime
import json
import os
import tempfile
import unittest
from types import SimpleNamespace
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import wakeup.wake as despertar  # noqa: E402
import core.records as registros  # noqa: E402
from wakeup import token_samples  # noqa: E402
import core.thresholds as umbrales  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
AHORA = datetime.datetime(2026, 12, 1, 9, 30, tzinfo=TZ)
BASE = {"entrada": 100, "cache": 0, "salida": 0}


class RelojFalso:
    """Doble de `token_samples.datetime`: fija el instante del muestreo."""

    def __init__(self, ahora):
        self.ahora = ahora
        self.datetime = SimpleNamespace(
            now=lambda: self.ahora,
            fromtimestamp=datetime.datetime.fromtimestamp,
        )


class LectorFalso:
    """Puerto doble: devuelve los totales y cuenta las lecturas por sesión."""

    def __init__(self, totales):
        self.totales = totales
        self.lecturas = []

    def crear(self, nombre, root):
        return self

    def detalle_sesion(self, sid):
        self.lecturas.append(sid)
        return {"totales": self.totales}


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(self.root)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PM-x": {"harness": "h", "id": "ses-x"}}, f)
        with open(token_samples.ruta_muestras(self.gestion), "w",
                  encoding="utf-8") as f:
            json.dump({"ses-x": {"ts": AHORA.timestamp() - 1200,
                                 "totales": BASE}}, f)
        self.lector = LectorFalso({"entrada": 110, "cache": 0, "salida": 0})
        self.reloj = RelojFalso(AHORA)
        for parche in (
            mock.patch.object(token_samples, "datetime", self.reloj),
            mock.patch.object(token_samples, "_dev_lector_puerto",
                              side_effect=self.lector.crear),
        ):
            parche.start()
            self.addCleanup(parche.stop)

    def filas(self):
        ruta = registros.ruta(self.gestion, "tokens")
        if not os.path.isfile(ruta):
            return []
        with open(ruta, encoding="utf-8") as f:
            return [json.loads(x) for x in f if x.strip()]

    def despertar(self, ahora):
        self.reloj.ahora = ahora
        # Puerto doble: el test no llama a ningún harness real.
        return despertar.despertar(self.root, "PM-x", crear=lambda h, r: mock.Mock())


class EventoDespertarTest(Base):
    def test_despertar_escribe_una_fila_con_el_lector_doble(self):
        self.despertar(AHORA)
        filas = self.filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["buzon"], "PM-x")
        self.assertEqual(filas[0]["rol"], "pm")
        self.assertEqual(filas[0]["tokens"],
                         {"entrada": 10, "cache": 0, "salida": 0})
        self.assertEqual(self.lector.lecturas, ["ses-x"])

    def test_dos_despertars_dentro_del_tope_escriben_una_sola_vez(self):
        self.despertar(AHORA)
        self.despertar(AHORA + datetime.timedelta(seconds=30))
        self.assertEqual(len(self.filas()), 1)
        self.assertEqual(self.lector.lecturas, ["ses-x"])

    def test_despertar_tras_el_tope_escribe_otra_fila(self):
        self.despertar(AHORA)
        self.despertar(AHORA + datetime.timedelta(minutes=11))
        self.assertEqual(len(self.filas()), 2)
        self.assertEqual(len(self.lector.lecturas), 2)

    def test_un_solo_camino_el_panel_y_el_fondo_ya_no_muestrean(self):
        def llamadas(rel):
            with open(os.path.join(HERE, "..", rel), encoding="utf-8") as f:
                arbol = ast.parse(f.read())
            return [n for n in ast.walk(arbol) if isinstance(n, ast.Call)
                    and isinstance(n.func, ast.Attribute)
                    and n.func.attr == "muestrear_tokens"]

        self.assertEqual(len(llamadas("wakeup/wake.py")), 1)
        self.assertEqual(llamadas("observe/panel.py"), [])
        self.assertEqual(llamadas("sweep/sweep.py"), [])

    def test_el_tope_vive_en_thresholds(self):
        self.assertEqual(token_samples.MUESTRA_INTERVALO_S,
                         umbrales.tokens_muestreo_cada_s)
        ruta = os.path.join(HERE, "..", "wakeup", "token_samples.py")
        with open(ruta, encoding="utf-8") as f:
            codigo = f.read()
        self.assertIn("umbrales.tokens_muestreo_cada_s", codigo)
        self.assertNotIn("MUESTRA_INTERVALO_S = 600", codigo)


if __name__ == "__main__":
    unittest.main()
