"""Candados COSTO-FONDO: medir en ms las tareas de fondo y cortar las que no hacen nada.

- La línea del jsonl se escribe también cuando la tarea se omite o falla.
- Un despertar sin correo pendiente termina sin esperar (rework3: el bucle ya
  no tiene parametro dormir; el tope real del test es el tiempo, no `sleep`).
"""
import json
import os
import sys
import tempfile
import time
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
sys.path.insert(0, HERE)

import costo_fondo  # noqa: E402
import despertar  # noqa: E402

class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        self.dir_barrido = os.path.join(self.tmp.name, "barrido")
        self.viejo_env = dict(os.environ)
        os.environ["AGENT_RELAY_BARRIDO_DIR"] = self.dir_barrido
        os.environ.pop("AGENT_RELAY_LIDER_PID", None)
        self.addCleanup(self._restaura_env)

    def _restaura_env(self):
        os.environ.clear()
        os.environ.update(self.viejo_env)


class LineaJsonlTest(Base):
    def test_omitido_y_error_tambien_dejan_linea(self):
        t0 = costo_fondo.ahora_ms()
        costo_fondo.anotar("sweep", self.root, t0, "omitido: intervalo")
        costo_fondo.anotar("sweep", self.root, t0, "error")
        with open(costo_fondo.ruta(self.root), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        self.assertEqual(len(filas), 2)
        for fila in filas:
            self.assertTrue({"tarea", "inicio_s", "duracion_ms",
                             "resultado", "ppid"} <= set(fila))
            self.assertEqual(fila["tarea"], "sweep")
            self.assertIsInstance(fila["duracion_ms"], float)
        res = costo_fondo.resumir(self.root)["sweep"]
        self.assertEqual((res["n"], res["omitido"], res["error"]), (2, 1, 1))

    def test_resumir_ignora_linea_rota_y_cuenta_las_validas(self):
        """Rojo sin el fix: una sola línea rota vaciaba todo el resumen.

        El bug de producción (43 líneas rotas de 11.000) se reproduce acá con
        10 válidas + 1 rota: `resumir` hoy devuelve {} porque atrapa ValueError
        y descarta todo el archivo.
        """
        os.makedirs(os.path.join(self.gestion, ".sesiones"), exist_ok=True)
        base = 1_700_000_000.0
        with open(costo_fondo.ruta(self.root), "w", encoding="utf-8") as f:
            for i in range(10):
                fila = {"tarea": "sweep", "inicio_s": base + i * 60.0,
                        "duracion_ms": 100.0 + i, "resultado": "hizo",
                        "ppid": 1}
                f.write(json.dumps(fila) + "\n")
            f.write("{esta linea no es JSON\n")
        res = costo_fondo.resumir(self.root)
        self.assertEqual(res["sweep"]["n"], 10)

    def test_resumen_p50_p95_y_llamadas_min(self):
        base = 1_700_000_000.0
        os.makedirs(os.path.join(self.gestion, ".sesiones"), exist_ok=True)
        for i in range(20):
            fila = {"tarea": "sweep", "inicio_s": base + i * 60.0,
                    "duracion_ms": float(100 + i * 10),
                    "resultado": "hizo", "ppid": 1}
            with open(costo_fondo.ruta(self.root), "a", encoding="utf-8") as f:
                f.write(json.dumps(fila) + "\n")
        res = costo_fondo.resumir(self.root)["sweep"]
        self.assertEqual(res["n"], 20)
        self.assertAlmostEqual(res["llamadas_min"], 20 / 19.0, places=2)
        self.assertEqual(res["p50_ms"], 195.0)
        durs = sorted(float(100 + i * 10) for i in range(20))
        self.assertEqual(res["p95_ms"], float(durs[int(20 * 0.95)]))


class DespertarRapidoTest(Base):
    def _harness_falso(self):
        h = mock.Mock()
        h.encontrar.return_value = "ses_falsa"
        h.estado.return_value = {"estado": "libre"}
        return h

    def test_sin_nada_que_entregar_no_espera_ni_lee_sesiones(self):
        """Sin no-leídos termina en ms: no lee sesiones ni espera nunca."""
        with open(os.path.join(self.root, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PM-X": {"harness": "opencode", "id": "ses_falsa"}}, f)
        h = self._harness_falso()
        crear = mock.Mock(return_value=h)
        # DESPERTAR-SIN-ESPERA rework3: ya no hay parametro dormir que
        # inyectar (el bucle no duerme ante ocupada); basta con que la
        # pasada sin no-leidos termine al tiro.
        t0 = time.monotonic()
        rc, linea = despertar.despertar(self.root, "PM-X", crear=crear)
        self.assertEqual(rc, 0)
        self.assertEqual(linea, "nothing new unread")
        crear.assert_called_once_with("opencode", self.root)
        h.encontrar.assert_not_called()
        h.estado.assert_not_called()
        h.enviar.assert_not_called()
        self.assertLess(time.monotonic() - t0, 2.0)
        with open(costo_fondo.ruta(self.root), encoding="utf-8") as f:
            filas = [json.loads(l) for l in f if l.strip()]
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["tarea"], "despertar")
        self.assertTrue(filas[0]["resultado"].startswith("omitido"))
        src = open(despertar.__file__, encoding="utf-8").read()
        self.assertIn("sin-no-leidos", src)
        self.assertLess(src.find("_crear_puerto(harness, root)"),
                        src.find("sin-no-leidos"))
        self.assertLess(src.find("sin-no-leidos"),
                        src.find("bucle_despertar"))

    def test_sin_sesion_no_toca_puerto(self):
        crear = mock.Mock(side_effect=AssertionError("no debe crear puerto"))
        rc, linea = despertar.despertar(self.root, "PM-Y", crear=crear)
        self.assertEqual(rc, 0)
        self.assertIn("skipped", linea)
        crear.assert_not_called()




if __name__ == "__main__":
    unittest.main()
