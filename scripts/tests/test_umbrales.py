"""Candado UMBRALES-UNICO (dueno M-406, parte 1): un solo archivo de umbrales.

- Los defaults globales valen exactamente los literales anteriores
  (movimiento puro: mismo valor, distinta direccion).
- Ningun lector (los 3 wake.py, despertar_nucleo, pr_watch) construye un
  umbral de tiempo con literales: todo numero de tiempo sale de umbrales.py.
- El archivo del proyecto (<gestion>/umbrales.json) sobrescribe por parcial;
  sin archivo rigen los defaults; el contenido invalido falla en voz alta.
- Los lectores honran el archivo del proyecto (punta a punta con claude).

Fuera del candado por diseno: los tests (fixtures con tiempos fijos),
presupuestos de ejecucion (`budget`, `older`, `timeout`) y defaults de CLI
que solo repiten la clave ya centralizada.
"""
import importlib.util
import json
import os
import re
import sys
import tempfile
import unittest

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/claude"))
import inbox  # noqa: E402
import umbrales  # noqa: E402

_spec = importlib.util.spec_from_file_location(
    "wake_claude_umbrales", os.path.join(HERE, "../../adapters/claude/wake.py"))
wake_claude = importlib.util.module_from_spec(_spec)
sys.modules["wake_claude_umbrales"] = wake_claude
_spec.loader.exec_module(wake_claude)

RAIZ = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
LECTORES = ["adapters/claude/wake.py", "adapters/codex/wake.py",
            "adapters/opencode/wake.py", "scripts/despertar_nucleo.py",
            "scripts/pr_watch.py"]
# Construir un umbral con literales: `10 * 60`, `30 * 60 * 1000`, `12 * 3600`
# o ms pelados. Las divisiones de despliegue (`/ 60`) y los presupuestos
# (`= 30.0`) no definen umbrales y quedan fuera a proposito.
LITERAL = re.compile(r"\b\d[\d_]*\s*\*\s*(60|3600|1000)\b|\b(60000|3600000)\b")
# Nombres de umbrales anteriores: no pueden volver como asignacion.
NOMBRES_VIEJOS = ("ESPERA", "WAIT", "RECENT_MS", "JOB_TOPE_MS",
                  "BLOQUEO_STALE_MIN", "INACTIVIDAD_MIN", "IDLE", "STALE",
                  "PAUSE_IDLE", "PAUSE_ALERT", "POLL", "INTERVALO",
                  "OCUPADA_FRESCURA_S", "GRACIA_CIERRE_MIN")
ASIGNACION = re.compile(r"^\s*(?:%s)\s*=" % "|".join(NOMBRES_VIEJOS))

ESPERADOS = {
    "claude_espera_s": 600, "claude_intervalo_s": 20,
    "codex_wait_s": 1800, "codex_poll_s": 20,
    "codex_ocupada_frescura_s": 900,
    "opencode_wait_s": 1800, "opencode_poll_s": 20,
    "idle_s": 1200, "stale_s": 43200,
    "recent_ms": 1800000, "job_tope_ms": 1800000,
    "inactividad_min": 60, "bloqueo_stale_min": 10,
    "pausa_idle_s": 300, "pausa_alerta_s": 900,
    "gracia_cierre_min": 30, "activos_min": 10,
    "dp_stop_min": 30, "dp_po_claude_min": 60, "dp_enjambre_min": 10,
    "dp_atasco_min": 15, "dp_atasco_wakes": 3,
}


class UmbralesTest(unittest.TestCase):
    def test_defaults_son_los_valores_historicos(self):
        self.assertEqual(umbrales.POR_DEFECTO, ESPERADOS)

    def test_sin_literales_de_tiempo_fuera_del_archivo(self):
        hallados = []
        for rel in LECTORES:
            with open(os.path.join(RAIZ, rel), encoding="utf-8") as f:
                for i, linea in enumerate(f, 1):
                    if LITERAL.search(linea):
                        hallados.append(f"{rel}:{i}: {linea.strip()}")
                    if ASIGNACION.match(linea):
                        hallados.append(f"{rel}:{i}: {linea.strip()}")
        self.assertEqual(hallados, [])

    def test_sin_archivo_rigen_defaults(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.assertEqual(umbrales.leer(tmp), umbrales.POR_DEFECTO)

    def test_proyecto_sobrescribe_parcial(self):
        with tempfile.TemporaryDirectory() as tmp:
            gestion = os.path.join(tmp, "g")
            os.makedirs(os.path.join(gestion, "inbox"))
            with open(os.path.join(gestion, "umbrales.json"), "w") as f:
                json.dump({"claude_espera_s": 42, "dp_stop_min": 7}, f)
            u = umbrales.leer(os.path.join(gestion, "inbox"))
            self.assertEqual(u["claude_espera_s"], 42)
            self.assertEqual(u["dp_stop_min"], 7)
            self.assertEqual(u["codex_wait_s"],
                             umbrales.POR_DEFECTO["codex_wait_s"])

    def test_invalido_falla_en_voz_alta(self):
        casos = ('{"claude_espera_s": "mucho"}', '{"inexistente": 1}',
                 '{"codex_wait_s": -5}', '[1, 2]',
                 '{"dp_atasco_wakes": true}')
        for texto in casos:
            with tempfile.TemporaryDirectory() as tmp:
                with open(os.path.join(tmp, "umbrales.json"), "w") as f:
                    f.write(texto)
                with self.assertRaises(ValueError, msg=texto):
                    umbrales.leer(tmp)

    def test_leer_devuelve_copias(self):
        with tempfile.TemporaryDirectory() as tmp:
            a = umbrales.leer(tmp)
            a["idle_s"] = -1
            self.assertEqual(umbrales.leer(tmp)["idle_s"],
                             umbrales.POR_DEFECTO["idle_s"])

    def test_driver_claude_honra_archivo_del_proyecto(self):
        with tempfile.TemporaryDirectory() as tmp:
            gestion = os.path.join(tmp, "g")
            root = os.path.join(gestion, "inbox")
            os.makedirs(root)
            with open(os.path.join(gestion, "umbrales.json"), "w") as f:
                json.dump({"claude_espera_s": 0,
                           "claude_intervalo_s": 0}, f)
            inbox.send(root, "PM-cc", "dev", "hola")
            antes_e, antes_o = (wake_claude.encontrar_sesion,
                                wake_claude.sesion_ocupada)
            wake_claude.encontrar_sesion = lambda root, pm: "sid-x"
            wake_claude.sesion_ocupada = lambda sid, **kw: True
            try:
                # Sin espera explicita: con defaults (600 s) esto dormiria;
                # con el archivo del proyecto (0 s) vuelve al tiro.
                r = wake_claude.run(root, "PM-cc")
            finally:
                wake_claude.encontrar_sesion = antes_e
                wake_claude.sesion_ocupada = antes_o
            self.assertIn("busy for 0 min", r)


if __name__ == "__main__":
    unittest.main()
