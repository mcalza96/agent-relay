import datetime as dt
import json
import os
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from io import StringIO
from unittest.mock import patch

import observe.improve as mejora
import observe.observe as observa
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


class MejoraTests(unittest.TestCase):
    def setUp(self):
        patcher = patch("observe.improve.observa.observa_escapes", return_value=[])
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_foto_defaults_y_indicadores_ciegos(self):
        with tempfile.TemporaryDirectory() as d:
            row = mejora.medir(d, ahora=dt.datetime(2026, 1, 1, tzinfo=dt.timezone.utc))
            self.assertEqual((row["intervalo_h"], row["n_minima"]), (1, 5))
            self.assertTrue(row["indicadores"]["lead_time_pending_merged"]["ciego"])
            self.assertTrue(row["indicadores"]["candados_neto"]["ciego"])
            self.assertIn("cierre", row["indicadores"])
            mejora.registrar(d, row)
            with open(os.path.join(d, ".sesiones", mejora.ARCHIVO)) as f:
                self.assertEqual(json.loads(f.readline()), row)

    def test_observa_conserva_salida_previa_en_gestion_falsa(self):
        salida_previa = """observa: <gestion>
1 segundo-plano: CIEGO (falta inbox/.bloqueos.log)
2 guard-otras-reglas: CIEGO (falta inbox/.bloqueos.log)
3 gate: CIEGO (falta .sesiones/gates.jsonl)
6 vigilante: CIEGO (falta inbox/.vigilante-turnos.log)
7 reap-sweep: CIEGO (falta .sesiones/reap.jsonl)
8 zombis: CIEGO (falta inbox/.zombis-pty.log)
9 wake: CIEGO (falta inbox/.wakes.log)
11 merge-cola: CIEGO (falta .sesiones/gates.jsonl)
12 politica-tests: CIEGO (falta .sesiones/gates.jsonl)
13 sin-question: CIEGO (falta inbox/.bloqueos.log)
14 candados-neto: CIEGO (falta .sesiones/aprobaciones.jsonl)
15 rojo-sin-fix: CIEGO (falta .sesiones/gates.jsonl)
16 cola-rojos: CIEGO (falta .sesiones/gates.jsonl)
17 gate-rapido: CIEGO (falta .sesiones/gates.jsonl)
18 suite: CIEGO (falta .sesiones/gates.jsonl)
22 merge-al-dia: CIEGO (falta .sesiones/gates.jsonl)
23 conflictos: CIEGO (falta .sesiones/gates.jsonl)
24 head-exacto: CIEGO (falta .sesiones/gates.jsonl)
25 cola-en-curso: CIEGO (falta .sesiones/gates.jsonl)
26 tope-merge: CIEGO (falta .sesiones/gates.jsonl)
27 cierre: recibos=0 status=- despliegue=- con-pr=0
"""
        with tempfile.TemporaryDirectory() as d:
            with patch.object(observa, "observa_escapes", return_value=[]):
                actual = observa.observa(d).replace(d, "<gestion>")
            self.assertEqual(actual, salida_previa)

    def test_dos_gestiones_archivos_separados(self):
        with tempfile.TemporaryDirectory() as base:
            dirs = [os.path.join(base, nombre) for nombre in ("a", "b")]
            for d in dirs:
                os.mkdir(d)
                mejora.registrar(d, mejora.medir(d))
            for d in dirs:
                with open(os.path.join(d, ".sesiones", mejora.ARCHIVO)) as f:
                    self.assertEqual(len(f.readlines()), 1)

    def test_config_mejora_opcional(self):
        with tempfile.TemporaryDirectory() as d:
            with open(str(config_local(d)), "w") as f:
                f.write("[mejora]\nintervalo_h = 3\nn_minima = 8\nindicadores = ['gate_total']\n")
            row = mejora.medir(d)
            self.assertEqual((row["intervalo_h"], row["n_minima"]), (3, 8))
            self.assertEqual(set(row["indicadores"]), {"gate_total"})

    def test_medicion_programada_reutiliza_funcion_medicion(self):
        with tempfile.TemporaryDirectory() as d:
            programada = mejora.programar(d, "2026-01-01T00:00:00Z", "gate_total")
            ahora = dt.datetime(2026, 1, 3, tzinfo=dt.timezone.utc)
            with patch.object(mejora, "medir", wraps=mejora.medir) as medir:
                mejora.medir_programada(d, programada, ahora)
            medir.assert_called_once_with(d, programada["proyecto"], ahora)
            self.assertEqual(programada["fecha_programada"], "2026-01-03T00:00:00+00:00")

    def test_accion_vencida_persiste_una_vez_y_repetir_es_idempotente(self):
        with tempfile.TemporaryDirectory() as d:
            mejora.programar(d, "2020-01-01T00:00:00Z", "gate_total")
            with patch.object(mejora.observa, "indicadores", return_value={
                    "gate_total": {"valor": 3, "n": 3, "ciego": False}}):
                for _ in range(2):
                    with redirect_stdout(StringIO()):
                        self.assertEqual(mejora.main([d, "mediciones-pendientes"]), 0)
            with open(os.path.join(d, ".sesiones", mejora.ARCHIVO), encoding="utf-8") as f:
                filas = [json.loads(linea) for linea in f if linea.strip()]
            realizadas = [f for f in filas if f.get("tipo") == "medicion_realizada"]
            self.assertEqual(len(realizadas), 1)
            self.assertEqual(realizadas[0]["resultado"], {"valor": 3, "n": 3, "ciego": False})

    def test_mediciones_pendientes_primera_vez_sin_archivo(self):
        with tempfile.TemporaryDirectory() as d:
            salida = StringIO()
            with redirect_stdout(salida):
                self.assertEqual(mejora.main([d, "mediciones-pendientes"]), 0)
            self.assertEqual(salida.getvalue(), "[]\n")
            self.assertFalse(os.path.exists(os.path.join(d, ".sesiones", mejora.ARCHIVO)))

    def test_n_menor_minima_se_conserva_sin_alertar(self):
        with tempfile.TemporaryDirectory() as d:
            with patch.object(mejora.observa, "indicadores", return_value={
                    "x": {"valor": 1, "n": 2, "ciego": False}}):
                row = mejora.medir(d)
            self.assertLess(row["indicadores"]["x"]["n"], row["n_minima"])
            self.assertNotIn("alerta", row)


if __name__ == "__main__":
    unittest.main()
