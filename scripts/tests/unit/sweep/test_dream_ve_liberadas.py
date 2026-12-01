"""DREAM-VE-LIBERADAS: dream mide a los devs ya liberados y a los lanzados sin harness explícito.

Hoy (2026-11-27) `observa devs` daba 66 de 71 devs «sin datos» por dos causas:
1. el log de `.lanzar` guardaba `harness: null` cuando el pedido no lo traía, y
   el lector no lo resolvía («harness sin lector»);
2. `liberar` archiva la sesión en `<gestión>/.sesiones/<mes>/<sid>.jsonl.gz` y la
   borra de la base viva; `detalle_sesion` solo leía la base viva.
"""
import gzip
import importlib.util
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import core.session_archive as archivo_sesiones  # noqa: E402
import launcher.launch as lanzar  # noqa: E402

SID = "ses_liberada0001"


def _harness_opencode():
    ruta = os.path.join(HERE, "..", "..", "adapters", "opencode", "harness.py")
    spec = importlib.util.spec_from_file_location("opencode_harness_dream", ruta)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class DreamVeLiberadasTest(unittest.TestCase):
    def test_sesion_liberada_se_lee_de_su_archivo(self):
        datos = {"id": SID, "sesion": {"id": SID, "tokens_input": 10, "tokens_output": 5,
                                       "tokens_reasoning": 1, "tokens_cache_read": 100},
                 "mensajes": [
                     {"tipo": "user", "data": {"time": {"created": 1000}, "text": "TO: dev"}},
                     {"tipo": "assistant", "data": {"time": {"created": 2000, "completed": 3000},
                      "content": [{"type": "tool", "tool": "read",
                                   "state": {"input": {"filePath": "/x.py"}, "output": "abc"}}]}}]}
        with tempfile.TemporaryDirectory() as gestion:
            os.makedirs(os.path.join(gestion, "inbox"))
            mes = os.path.join(gestion, ".sesiones", "2026-11")
            os.makedirs(mes)
            with gzip.open(os.path.join(mes, SID + ".jsonl.gz"), "wt", encoding="utf-8") as f:
                f.write("\n".join(archivo_sesiones._lineas(datos)) + "\n")
            viva = os.path.join(gestion, "vacia.db")  # la base viva ya no tiene la sesión
            db = sqlite3.connect(viva)
            db.execute("create table session_v2 (id)")
            db.execute("create table session (id)")
            db.commit()
            db.close()
            h = _harness_opencode().crear(os.path.join(gestion, "inbox"), db_path=viva)
            detalle = h.detalle_sesion(SID)
        self.assertEqual(len(detalle["turnos"]), 1)
        self.assertEqual(detalle["turnos"][0]["herramientas"][0]["herramienta"], "read")
        self.assertEqual(detalle["totales"]["entrada"], 10)

    def test_sesion_sin_base_ni_archivo_sigue_sin_datos(self):
        with tempfile.TemporaryDirectory() as gestion:
            os.makedirs(os.path.join(gestion, "inbox"))
            viva = os.path.join(gestion, "vacia.db")
            sqlite3.connect(viva).execute("create table session_v2 (id)").connection.commit()
            h = _harness_opencode().crear(os.path.join(gestion, "inbox"), db_path=viva)
            with self.assertRaises(KeyError):
                h.detalle_sesion(SID)

    def test_log_de_lanzar_guarda_el_harness_resuelto(self):
        with tempfile.TemporaryDirectory() as root:
            os.makedirs(os.path.join(root, ".lanzar"))
            claim = os.path.join(root, ".lanzar", "P-1.claim")
            open(claim, "w").close()
            entry = {"id": "P-1", "pm": "PM-x", "ticket": "T", "project": root, "harness": None, "_path": claim}
            with mock.patch.object(lanzar, "_dev_config", return_value=("opencode", None)):
                lanzar._record_session_locked(root, entry, SID)
            with open(lanzar.log_path(root), encoding="utf-8") as f:
                registro = json.loads(f.read().strip().splitlines()[-1])
        self.assertEqual(registro["harness"], "opencode")


if __name__ == "__main__":
    unittest.main()
