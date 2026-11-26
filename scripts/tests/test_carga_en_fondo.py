"""CARGA-EN-FONDO: la carga la registra el fondo y el panel no muestra un dato viejo como actual.

2026-11-26 19:56: el panel mostraba carga 22,2 (fila de las 16:59) con la carga
real en 6,7. El único productor era `lanzar.main` (camino del plugin) y el
plugin dejó de lanzar al reiniciarse el servicio.

Candados:
1. Una fila de carga más vieja que CARGA_VIGENCIA_S sale CIEGO, no como «ahora».
2. Una fila reciente sí cuenta.
3. El fondo (`barrido.py`) es el único productor: `lanzar.py` no registra carga.
"""
import ast
import datetime
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import pulso  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
AHORA = datetime.datetime(2026, 11, 26, 19, 56, tzinfo=TZ)


class CargaEnFondoTest(unittest.TestCase):
    def foto_con_fila(self, hace_s):
        with tempfile.TemporaryDirectory() as g:
            os.makedirs(os.path.join(g, ".sesiones"))
            ts = (AHORA - datetime.timedelta(seconds=hace_s)).isoformat()
            with open(os.path.join(g, ".sesiones", "carga.jsonl"), "w", encoding="utf-8") as f:
                f.write(json.dumps({"ts": ts, "carga_1m": 22.2, "suites": 1, "ncpu": 10}) + "\n")
            estado = pulso.Pulso(g, ahora=AHORA)
            return estado.foto()["ahora"]["carga"], estado.ultima_carga()

    def test_fila_vieja_sale_ciega(self):
        ahora, ultima = self.foto_con_fila(pulso.CARGA_VIGENCIA_S + 60)
        self.assertIsNone(ahora["carga_1m"])
        self.assertFalse(ultima["cubierto"])

    def test_fila_reciente_cuenta(self):
        ahora, ultima = self.foto_con_fila(60)
        self.assertEqual(ahora["carga_1m"], 22.2)
        self.assertTrue(ultima["cubierto"])

    def test_el_fondo_es_el_unico_productor(self):
        def llama(archivo):
            arbol = ast.parse((SCRIPTS / archivo).read_text(encoding="utf-8"))
            return any(isinstance(n, ast.Attribute) and n.attr == "registrar"
                       and isinstance(n.value, ast.Name) and n.value.id == "carga"
                       for n in ast.walk(arbol))
        self.assertTrue(llama("barrido.py"))
        self.assertFalse(llama("lanzar.py"))


if __name__ == "__main__":
    unittest.main()
