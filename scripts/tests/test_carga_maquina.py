"""Candados CARGA-MAQUINA: serie de carga y memoria, una fila por minuto.

- el tick líder escribe exactamente una fila con todos los campos; uno que
  no es líder no escribe;
- el tick que sale por «otro tick en curso» o «candado tomado» también
  escribe su fila;
- un error al muestrear o escribir deja la fila sin ese campo (o `null`) y
  el tick termina con 0;
- el `top` no trae argumentos (un `--token secreto` no se filtra);
- el archivo no pasa del tope de líneas;
- ningún archivo nuevo del núcleo nombra un harness;
- la muestra tarda menos de 0,5 s (con dobles, no con la máquina real).
"""
import fcntl
import json
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
sys.path.insert(0, HERE)
from integracion import salta_en_rapido
import barrido_lider  # noqa: E402
# `lanzar` antes que `carga`: con adapters/opencode al frente del path,
# `import lanzar` trae el nucleo parcheado por el adapter (`_reconcile_claims`
# y PROPIO); si `carga` se importara primero, su `sys.path.insert(0, scripts)`
# haria que `lanzar` resolviera al nucleo sin parches (NameError en
# try_launch_one para los modulos que corran despues en el mismo proceso).
import lanzar  # noqa: E402
import carga  # noqa: E402
import inbox  # noqa: E402
import frontera  # noqa: E402

CAMPOS = ("ts", "buzon", "carga_1m", "carga_5m", "carga_15m", "ncpu",
          "mem_total_mb", "mem_libre_mb", "mem_recuperable_mb",
          "devs", "suites", "top")

PS_FALSO = ("  PID %CPU    RSS COMM\n"
            "    1  0.0   5000 init\n"
            "  424 95.0 200000 /usr/local/bin/motor --token secreto\n"
            "   77 12.5  80000 /sbin/otro\n")


def _ps_falso(*args, **kwargs):
    return mock.Mock(stdout=PS_FALSO)


class MuestreoTest(unittest.TestCase):
    def test_fila_trae_todos_los_campos(self):
        with mock.patch.object(carga.subprocess, "run", side_effect=_ps_falso):
            with mock.patch.object(carga, "_memoria",
                                   return_value={"mem_total_mb": 8000.0, "mem_libre_mb": 1000.0,
                                                 "mem_recuperable_mb": 500.0}):
                fila = carga.muestrear("/tmp/x/inbox")
        for campo in CAMPOS:
            self.assertIn(campo, fila, f"falta el campo {campo}")
        self.assertEqual(fila["buzon"], "/tmp/x/inbox")
        self.assertIsInstance(fila["carga_1m"], float)
        self.assertGreaterEqual(fila["ncpu"], 1)
        self.assertEqual(len(fila["top"]), 3)
        for proc in fila["top"]:
            self.assertEqual(set(proc), {"pid", "cpu", "rss_mb", "nombre"})

    def test_top_ordenado_y_sin_argumentos(self):
        with mock.patch.object(carga.subprocess, "run", side_effect=_ps_falso):
            top = carga._top()
        self.assertEqual([p["nombre"] for p in top], ["motor", "otro", "init"])
        texto = json.dumps(top)
        self.assertNotIn("secreto", texto)
        self.assertNotIn("--token", texto)
        for proc in top:
            self.assertNotIn("/", proc["nombre"])
            self.assertNotIn(" ", proc["nombre"])

    def test_error_deja_null_y_no_levanta(self):
        with mock.patch.object(carga, "_memoria", side_effect=RuntimeError("sin vm")):
            with mock.patch.object(carga, "_top", side_effect=RuntimeError("sin ps")):
                with mock.patch.object(carga, "_cargas", return_value=None):
                    with mock.patch.object(carga, "_devs", return_value=None):
                        with mock.patch.object(carga, "_suites", return_value=None):
                            fila = carga.muestrear("/tmp/x/inbox")
        for campo in CAMPOS:
            self.assertIn(campo, fila)
        self.assertIsNone(fila["mem_total_mb"])
        self.assertIsNone(fila["top"])
        self.assertIsNone(fila["devs"])


class RegistroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)

    def _ruta(self):
        return carga.ruta(self.root)

    def test_registra_una_fila_y_recorta_al_tope(self):
        # Archivo sobre el tope y sobre el umbral de recorte: registrar debe
        # dejarlo en CARGA_MAX_LINEAS con la fila nueva al final.
        fila = {"ts": "x", "buzon": self.root}
        relleno = "y" * 80
        with mock.patch.object(carga, "muestrear", return_value=fila):
            path = self._ruta()
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w", encoding="utf-8") as f:
                for i in range(carga.CARGA_MAX_LINEAS + 500):
                    f.write(json.dumps({"ts": f"vieja-{i}", "relleno": relleno}) + "\n")
            carga.registrar(self.root)
        with open(path, encoding="utf-8") as f:
            lineas = f.readlines()
        self.assertLessEqual(len(lineas), carga.CARGA_MAX_LINEAS)
        self.assertEqual(json.loads(lineas[-1]), fila)

    def test_error_al_muestrear_no_rompe(self):
        with mock.patch.object(carga, "muestrear", side_effect=RuntimeError("caida")):
            carga.registrar(self.root)  # no levanta
        self.assertFalse(os.path.exists(self._ruta()))

    def test_tope_cubre_al_menos_7_dias(self):
        self.assertGreaterEqual(carga.CARGA_MAX_LINEAS, 7 * 24 * 60)


class FuenteLimpiaTest(unittest.TestCase):
    def test_nucleo_nuevo_sin_nombres_de_harness(self):
        ruta = os.path.join(HERE, "..", "carga.py")
        raiz = os.path.abspath(os.path.join(HERE, "..", ".."))
        self.assertEqual([v for v in frontera.violaciones(raiz)
                          if v[0] == "R2" and v[1] == "scripts/carga.py"], [])
        with open(ruta, encoding="utf-8") as f:
            self.assertNotIn("codex", f.read().lower())


class RapidezTest(unittest.TestCase):
    def test_muestra_completa_bajo_medio_segundo_con_dobles(self):
        with mock.patch.object(carga, "_cargas",
                               return_value={"carga_1m": 1.0, "carga_5m": 1.0,
                                             "carga_15m": 1.0, "ncpu": 8}):
            with mock.patch.object(carga, "_memoria",
                                   return_value={"mem_total_mb": 1.0, "mem_libre_mb": 1.0,
                                                 "mem_recuperable_mb": 1.0}):
                with mock.patch.object(carga, "_top", return_value=[]):
                    with mock.patch.object(carga, "_devs", return_value=0):
                        with mock.patch.object(carga, "_suites", return_value=0):
                            inicio = time.monotonic()
                            fila = carga.muestrear("/tmp/x/inbox")
                            demorado = time.monotonic() - inicio
        self.assertLess(demorado, 0.5, f"la muestra tardó {demorado:.3f} s con dobles")
        self.assertEqual(fila["devs"], 0)


@salta_en_rapido
class TickLiderTest(unittest.TestCase):
    """El tick real escribe la fila solo cuando es líder (usa `ps` real)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        aislado = os.path.join(self.tmp.name, "barrido")
        os.makedirs(aislado)
        self._env = mock.patch.dict(os.environ, {barrido_lider.DIR_ENV: aislado})
        self._env.start()
        self.addCleanup(self._env.stop)
        self._lanzar = mock.patch.object(lanzar, "try_launch_one", return_value=None)
        self._lanzar.start()
        self.addCleanup(self._lanzar.stop)

    def _filas(self):
        path = carga.ruta(self.root)
        if not os.path.exists(path):
            return []
        with open(path, encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()]

    def test_lider_escribe_exactamente_una_fila(self):
        self.assertEqual(lanzar.main([self.root]), 0)
        filas = self._filas()
        self.assertEqual(len(filas), 1)
        for campo in CAMPOS:
            self.assertIn(campo, filas[0])
        self.assertEqual(filas[0]["buzon"], os.path.abspath(self.root))
        if filas[0]["top"] is not None:
            self.assertLessEqual(len(filas[0]["top"]), 5)
            for proc in filas[0]["top"]:
                self.assertNotIn("/", proc["nombre"])

    def test_no_lider_no_escribe(self):
        with mock.patch.object(barrido_lider, "soy_lider", return_value=False):
            self.assertEqual(lanzar.main([self.root]), 0)
        self.assertEqual(self._filas(), [])

    def test_otro_tick_en_curso_tambien_escribe(self):
        os.makedirs(lanzar.qdir_of(self.root), exist_ok=True)
        with open(os.path.join(lanzar.qdir_of(self.root), lanzar.TICK_LOCK), "a+") as fh:
            fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.assertEqual(lanzar.main([self.root]), 0)
        filas = self._filas()
        self.assertEqual(len(filas), 1)
        tick = Path(self.root, ".lanzar", "tick.log").read_text(encoding="utf-8")
        self.assertIn("otro tick en curso", tick)

    def test_candado_tomado_tambien_escribe(self):
        with inbox.launch_lock(self.root):
            self.assertEqual(lanzar.main([self.root]), 0)
        self.assertEqual(len(self._filas()), 1)

    def test_error_en_registro_no_rompe_el_tick(self):
        with mock.patch.object(carga, "registrar", side_effect=RuntimeError("disco lleno")):
            self.assertEqual(lanzar.main([self.root]), 0)

    def test_muestra_real_no_levanta(self):
        fila = carga.muestrear(self.root)
        for campo in CAMPOS:
            self.assertIn(campo, fila)


if __name__ == "__main__":
    unittest.main()
