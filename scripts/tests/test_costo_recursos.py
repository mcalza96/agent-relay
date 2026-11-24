"""Candados COSTO-RECURSOS: CPU, memoria y espera en cada fila.

Parte 1 (`costo-fondo.jsonl`):
- Rojo sin el fix: una fila escrita por `anotar` trae `cpu_ms`,
  `rss_max_mb` y `espera_ms`.
- Un `anotar` con `getrusage` que falla (doble) sigue escribiendo la fila
  sin esos campos y no lanza.
- La conversión de `ru_maxrss` es correcta en Darwin y en Linux (doble de
  `sys.platform`).
- La fila JS trae `cpu_ms` numérico.

Parte 2 (`gates.jsonl`): los mismos tres campos en la fila del gate, medidos
con `RUSAGE_CHILDREN` del proceso que corre la suite (`gate_cola`).

`COSTO_RECURSOS_FUENTE` / `COSTO_RECURSOS_INBOX_JS` /
`COSTO_RECURSOS_GATE_COLA` apuntan a otra copia de los fuentes para el
rojo-sin-fix (sin stashes, que se comparten entre worktrees).
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, HERE)

_FUENTE = os.environ.get("COSTO_RECURSOS_FUENTE")
if _FUENTE:  # rojo-sin-fix: la versión pristine de `git show HEAD:...`
    import importlib.util
    _spec = importlib.util.spec_from_file_location("costo_fondo", _FUENTE)
    costo_fondo = importlib.util.module_from_spec(_spec)
    sys.modules["costo_fondo"] = costo_fondo
    _spec.loader.exec_module(costo_fondo)
else:
    import costo_fondo  # noqa: E402
from integracion import integracion  # noqa: E402

import resource as _resource_mod  # noqa: E402

_GATE_COLA = os.environ.get("COSTO_RECURSOS_GATE_COLA")
if _GATE_COLA:  # rojo-sin-fix: copia pristine de `git show <base>:...`
    import importlib.util
    _spec = importlib.util.spec_from_file_location("gate_cola", _GATE_COLA)
    gate_cola = importlib.util.module_from_spec(_spec)
    sys.modules["gate_cola"] = gate_cola
    _spec.loader.exec_module(gate_cola)
else:
    import gate_cola  # noqa: E402
from dw import gate as dw_gate  # noqa: E402
from dw import origen as dw_origen  # noqa: E402
import gestion  # noqa: E402

RAIZ = os.path.dirname(os.path.dirname(HERE))
INBOX_JS = os.environ.get("COSTO_RECURSOS_INBOX_JS",
                          os.path.join(RAIZ, "adapters", "opencode", "inbox.js"))
TIENE_NODE = shutil.which("node") is not None


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "gestion")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)

    def _filas(self):
        with open(costo_fondo.ruta(self.root), encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()]


class FilaRecursosTest(Base):
    def test_anotar_trae_cpu_rss_y_espera(self):
        """Rojo sin el fix: la fila trae cpu_ms, rss_max_mb y espera_ms."""
        t0 = costo_fondo.ahora_ms()
        costo_fondo.anotar("carga", self.root, t0, "hizo")
        (fila,) = self._filas()
        for campo in ("cpu_ms", "rss_max_mb", "espera_ms"):
            self.assertIn(campo, fila)
            self.assertIsInstance(fila[campo], (int, float))
        self.assertGreaterEqual(fila["cpu_ms"], 0)
        self.assertGreater(fila["rss_max_mb"], 0)
        self.assertGreaterEqual(fila["espera_ms"], 0)
        self.assertAlmostEqual(
            fila["espera_ms"],
            max(fila["duracion_ms"] - fila["cpu_ms"], 0.0), places=2)

    def test_getrusage_doble_falla_escribe_sin_campos(self):
        """Sin CPU/RSS la fila igual se escribe y `anotar` no lanza."""
        with mock.patch.object(costo_fondo, "resource") as rec:
            rec.RUSAGE_SELF = 0
            rec.RUSAGE_CHILDREN = 1
            rec.getrusage.side_effect = OSError("sin getrusage")
            costo_fondo.anotar("carga", self.root, costo_fondo.ahora_ms(),
                               "hizo")
            self.assertEqual(rec.getrusage.call_count, 2)
        (fila,) = self._filas()
        for campo in ("cpu_ms", "rss_max_mb", "espera_ms"):
            self.assertNotIn(campo, fila)

    def test_conversion_ru_maxrss_darwin_y_linux(self):
        """Doble de `sys.platform`: bytes en Darwin, KB en Linux."""
        for plataforma, maxrss, esperado_mb in (
                ("darwin", 2 * 1024 * 1024, 2.0),
                ("linux", 2 * 1024, 2.0)):
            with self.subTest(plataforma=plataforma):
                self.assertEqual(
                    costo_fondo._rss_mb(maxrss, plataforma), esperado_mb)
        falso = mock.Mock()
        falso.RUSAGE_SELF = 0
        falso.RUSAGE_CHILDREN = 1

        def _uso(quien):
            if quien == 0:
                return SimpleNamespace(ru_utime=0.01, ru_stime=0.02,
                                       ru_maxrss=4 * 1024 * 1024)
            return SimpleNamespace(ru_utime=0.03, ru_stime=0.04,
                                   ru_maxrss=2 * 1024 * 1024)
        falso.getrusage.side_effect = _uso
        with (mock.patch.object(costo_fondo, "resource", falso),
              mock.patch.object(costo_fondo.sys, "platform", "darwin")):
            rec = costo_fondo._recursos()
        self.assertEqual(rec, {"cpu_ms": 100.0, "rss_max_mb": 4.0})
        with (mock.patch.object(costo_fondo, "resource", falso),
              mock.patch.object(costo_fondo.sys, "platform", "linux")):
            rec = costo_fondo._recursos()
        self.assertEqual(rec, {"cpu_ms": 100.0, "rss_max_mb": 4096.0})

    def test_omision_fusionada_acumula_cpu_y_maximo_rss(self):
        t0 = (int(costo_fondo.ahora_ms()) // 60000) * 60000
        for _ in range(3):
            costo_fondo.anotar("reap", self.root, t0, "omitido: intervalo")
        (fila,) = self._filas()
        self.assertEqual(fila.get("n"), 3)
        if "cpu_ms" in fila:  # solo con getrusage real
            self.assertGreaterEqual(fila["cpu_ms"], 0)
            self.assertGreaterEqual(fila.get("espera_ms", 0), 0)


class GateFilaRecursosTest(Base):
    """Parte 2: la fila de `gates.jsonl` trae CPU, RSS y espera de la suite.

    Sin suite real ajena: el pedido se corre con un doble de `_ejecutar` que
    escribe la fila por el escritor real (`dw.origen._registrar_gate`), igual
    que hace el gate. Todo lo demas (gestion, origen, turnos) son dobles.
    """

    def setUp(self):
        super().setUp()
        os.makedirs(os.path.join(self.gestion, "inbox"), exist_ok=True)
        self.proyecto = os.path.join(self.tmp.name, "app")
        os.makedirs(self.proyecto)
        self.pedido = {"tipo": "entrega", "project": self.proyecto,
                       "sha": "a" * 40, "root": self.root, "request_id": "r"}
        self.fila = {"inicio": "2026-11-24T16:00:00-03:00",
                     "proyecto": "app", "sha": "a" * 40,
                     "resultado": "ok", "duracion_s": 2}
        self._turnos = mock.patch.dict(
            os.environ,
            {gate_cola.TURNOS_DIR_ENV: os.path.join(self.tmp.name, "turnos")})
        self._turnos.start()
        self.addCleanup(self._turnos.stop)
        self._raiz = mock.patch.object(
            gestion, "raiz_gestion", return_value=self.gestion)
        self._raiz.start()
        self.addCleanup(self._raiz.stop)
        self._origen = mock.patch.object(
            dw_origen, "_origen_registrado", return_value=(True, ""))
        self._origen.start()
        self.addCleanup(self._origen.stop)

    def _correr(self):
        def _ejecutar(pedido):
            dw_gate._registrar_gate(pedido["project"], dict(self.fila))
            return "ok", ""

        with mock.patch.object(gate_cola, "_ejecutar", side_effect=_ejecutar):
            gate_cola._ejecutar_con_turno(self.pedido)
        ruta = os.path.join(self.gestion, ".sesiones", "gates.jsonl")
        with open(ruta, encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()][-1]

    def test_fila_gate_trae_cpu_rss_y_espera(self):
        """Rojo sin el fix: la fila del gate no trae los tres campos."""
        antes = SimpleNamespace(ru_utime=0.01, ru_stime=0.02,
                                ru_maxrss=4 * 1024 * 1024)
        despues = SimpleNamespace(ru_utime=0.04, ru_stime=0.05,
                                  ru_maxrss=8 * 1024 * 1024)
        with mock.patch.object(_resource_mod, "getrusage",
                               side_effect=[antes, despues]):
            fila = self._correr()
        for campo in ("cpu_ms", "rss_max_mb", "espera_ms"):
            self.assertIn(campo, fila)
            self.assertIsInstance(fila[campo], (int, float))
            self.assertGreaterEqual(fila[campo], 0)
        self.assertAlmostEqual(
            fila["espera_ms"],
            max(fila["duracion_s"] * 1000.0 - fila["cpu_ms"], 0.0), places=2)

    def test_getrusage_falla_escribe_sin_campos(self):
        """Si falla la lectura de los hijos, la fila se escribe igual."""
        antes = SimpleNamespace(ru_utime=0.01, ru_stime=0.02,
                                ru_maxrss=4 * 1024 * 1024)
        with mock.patch.object(_resource_mod, "getrusage",
                               side_effect=[antes, OSError("sin getrusage")]) as usar:
            fila = self._correr()
        self.assertEqual(usar.call_count, 2)
        for campo in ("cpu_ms", "rss_max_mb", "espera_ms"):
            self.assertNotIn(campo, fila)

    def test_conversion_ru_maxrss_darwin_y_linux(self):
        """Doble de `sys.platform`: bytes en Darwin, KB en Linux."""
        antes = SimpleNamespace(ru_utime=0.01, ru_stime=0.02,
                                ru_maxrss=2 * 1024 * 1024)
        despues = SimpleNamespace(ru_utime=0.04, ru_stime=0.05,
                                  ru_maxrss=4 * 1024 * 1024)
        for plataforma, esperado_mb in (("darwin", 4.0), ("linux", 4096.0)):
            with self.subTest(plataforma=plataforma):
                with (mock.patch.object(_resource_mod, "getrusage",
                                        side_effect=[antes, despues]),
                      mock.patch.object(sys, "platform", plataforma)):
                    fila = self._correr()
                self.assertEqual(fila["cpu_ms"], 60.0)
                self.assertEqual(fila["rss_max_mb"], esperado_mb)
                self.assertEqual(fila["espera_ms"], 1940.0)

    def test_rss_igual_al_baseline_no_escribe_campo(self):
        """`ru_maxrss` es acumulado: si no subio, no es de este gate."""
        antes = SimpleNamespace(ru_utime=0.01, ru_stime=0.02,
                                ru_maxrss=4 * 1024 * 1024)
        despues = SimpleNamespace(ru_utime=0.04, ru_stime=0.05,
                                  ru_maxrss=4 * 1024 * 1024)
        with mock.patch.object(_resource_mod, "getrusage",
                               side_effect=[antes, despues]):
            fila = self._correr()
        self.assertNotIn("rss_max_mb", fila)
        self.assertIn("cpu_ms", fila)
        self.assertIn("espera_ms", fila)


@integracion
@unittest.skipUnless(TIENE_NODE, "sin node: no se prueba el escritor JS")
class EscritorJsRecursosTest(Base):
    def setUp(self):
        super().setUp()
        os.makedirs(os.path.join(self.gestion, ".sesiones"), exist_ok=True)

    def _node(self, script):
        r = subprocess.run(["node", "--input-type=module", "-e", script],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, msg=r.stderr)
        return r

    def test_fila_js_trae_cpu_ms_numerico(self):
        """Rojo sin el fix: `anotarTick` escribe `cpu_ms` numérico."""
        t0 = (int(costo_fondo.ahora_ms()) // 60000) * 60000
        self._node(
            "const m = await import(%r);\n"
            "m.anotarTick(%r, %d, %r);\n"
            "m.anotarTick(%r, %d, %r);\n"
            "m.anotarTick(%r, %d, %r);\n"
            % (INBOX_JS, self.root, t0, "hizo",
               self.root, t0, "omitido: no-lider",
               self.root, t0, "omitido: no-lider"))
        filas = self._filas()
        self.assertEqual(len(filas), 2)
        for fila in filas:
            self.assertIn("cpu_ms", fila)
            self.assertIsInstance(fila["cpu_ms"], (int, float))
            self.assertGreaterEqual(fila["cpu_ms"], 0)
        fusionada = next(f for f in filas
                         if f["resultado"] == "omitido: no-lider")
        self.assertEqual(fusionada.get("n"), 2)


if __name__ == "__main__":
    unittest.main()
