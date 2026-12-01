"""PANEL-TOKENS P2: pintar el panel es el evento que muestrea PO/PM.

Criterio 3 del ticket: una pintada escribe una fila en `tokens.jsonl` con el
lector doble; dos pintadas dentro del tope escriben una sola vez. Sin el fix
el panel no llama al muestreador y no aparece ninguna fila: falla la aserción,
no el import ni una excepción. El tope se lee de `umbrales`, no es un literal.
"""
import ast
import datetime
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import carga  # noqa: E402
import observa_devs  # noqa: E402
import panel  # noqa: E402
import registros  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
AHORA = datetime.datetime(2026, 12, 1, 9, 30, tzinfo=TZ)
BASE = {"entrada": 100, "cache": 0, "salida": 0}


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
        self.inbox = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(self.inbox)
        with open(os.path.join(self.inbox, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PM-x": {"harness": "h", "id": "ses-x"}}, f)
        with open(observa_devs.ruta_muestras(self.gestion), "w",
                  encoding="utf-8") as f:
            json.dump({"ses-x": {"ts": AHORA.timestamp() - 1200,
                                 "totales": BASE}}, f)
        self.lector = LectorFalso({"entrada": 110, "cache": 0, "salida": 0})
        for parche in (
            mock.patch.object(observa_devs, "_dev_lector_puerto",
                              side_effect=self.lector.crear),
            mock.patch.object(carga, "maquina", return_value={
                "cubierto": True, "carga_1m": 1.0}),
            mock.patch.object(carga, "_devs", return_value=None),
            mock.patch.object(carga, "_suites", return_value=None),
        ):
            parche.start()
            self.addCleanup(parche.stop)

    def filas(self):
        ruta = registros.ruta(self.gestion, "tokens")
        if not os.path.isfile(ruta):
            return []
        with open(ruta, encoding="utf-8") as f:
            return [json.loads(x) for x in f if x.strip()]

    def pintar(self, ahora):
        return panel.Panel(self.gestion, ahora=ahora).refresco()


class EventoPanelTest(Base):
    def test_pintar_escribe_una_fila_con_el_lector_doble(self):
        self.pintar(AHORA)
        filas = self.filas()
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["buzon"], "PM-x")
        self.assertEqual(filas[0]["rol"], "pm")
        self.assertEqual(filas[0]["tokens"],
                         {"entrada": 10, "cache": 0, "salida": 0})
        self.assertEqual(self.lector.lecturas, ["ses-x"])

    def test_dos_pintadas_dentro_del_tope_escriben_una_sola_vez(self):
        self.pintar(AHORA)
        self.pintar(AHORA + datetime.timedelta(seconds=30))
        self.assertEqual(len(self.filas()), 1)
        self.assertEqual(self.lector.lecturas, ["ses-x"])

    def test_pintada_tras_el_tope_escribe_otra_fila(self):
        self.pintar(AHORA)
        self.pintar(AHORA + datetime.timedelta(minutes=11))
        self.assertEqual(len(self.filas()), 2)
        self.assertEqual(len(self.lector.lecturas), 2)

    def test_un_solo_camino_el_fondo_ya_no_muestrea(self):
        ruta = os.path.join(HERE, "..", "sweep", "sweep.py")
        with open(ruta, encoding="utf-8") as f:
            arbol = ast.parse(f.read())
        llamadas = [n for n in ast.walk(arbol) if isinstance(n, ast.Call)
                    and isinstance(n.func, ast.Attribute)
                    and n.func.attr == "muestrear_tokens"]
        self.assertEqual(llamadas, [])

    def test_el_tope_vive_en_thresholds(self):
        ruta = os.path.join(HERE, "..", "observe", "observe_devs.py")
        with open(ruta, encoding="utf-8") as f:
            codigo = f.read()
        self.assertIn("umbrales.tokens_muestreo_cada_s", codigo)
        self.assertNotIn("MUESTRA_INTERVALO_S = 600", codigo)


if __name__ == "__main__":
    unittest.main()
