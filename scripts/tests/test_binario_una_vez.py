"""GATE-CPU-DOBLE: importar no compila; el gate compila una vez por árbol.

Dobles en memoria: `subprocess.run` espiado, sin red, sin procesos reales y sin
cargo. Cubre el contrato de los 4 workers del `python_parallel`: solo importan
el paquete, y el binario ya debe estar cuando lo hacen.

Ejecutar: `cd scripts && python3 -m unittest tests.test_binario_una_vez`.
"""
import atexit
import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

import core.config as gestion
from tests import binario_relay as helper

MENSAJE = "sin binario relay: corre `cargo build --release` (RUST-00)"
ADAPTER = Path(__file__).resolve().parents[2] / "adapters" / "gate" / "python_unittest.py"
CANDADO_GLOBAL = True  # walks the tree (crates), so the incremental gate always runs it


class BinarioUnaVezTest(unittest.TestCase):
    def test_importar_paquete_no_invoca_cargo(self):
        # Ejecuta el `__init__.py` REAL en un módulo aparte: los parches
        # globales (TestCase.run, Popen, atexit, sys.path, HOME, raiz_gestion)
        # se doblan para no repetir los del paquete ya importado por el gate.
        raiz = Path(__file__).resolve().parent
        archivo = raiz / "__init__.py"
        codigo = compile(archivo.read_text(encoding="utf-8"), str(archivo), "exec")
        with tempfile.TemporaryDirectory(prefix="binario-una-vez-") as temporal:
            falso = Path(temporal) / "relay"
            falso.write_text("binario de prueba\n", encoding="utf-8")
            paquete = types.ModuleType("tests_importado_una_vez")
            paquete.__package__ = paquete.__name__
            paquete.__path__ = [str(raiz)]
            paquete.__file__ = str(archivo)
            sys.modules[paquete.__name__] = paquete
            sys.modules[paquete.__name__ + ".binario_relay"] = helper
            with mock.patch.object(helper, "BINARIO", falso), \
                 mock.patch("subprocess.run",
                            side_effect=AssertionError("cargo en el import")) as spy, \
                 mock.patch.dict(os.environ, {}, clear=False), \
                 mock.patch.object(sys, "path", list(sys.path)), \
                 mock.patch.object(atexit, "register", lambda *a, **k: None), \
                 mock.patch.object(gestion, "raiz_gestion", gestion.raiz_gestion), \
                 mock.patch.object(unittest.TestCase, "run", lambda self, result=None: None), \
                 mock.patch.object(subprocess.Popen, "__init__", lambda self, *a, **k: None):
                try:
                    exec(codigo, paquete.__dict__)
                finally:
                    sys.modules.pop(paquete.__name__ + ".binario_relay", None)
                    sys.modules.pop(paquete.__name__, None)
                    for llave in ("_GESTION_TESTS", "_HOME_TESTS"):
                        directorio = paquete.__dict__.get(llave)
                        if directorio:
                            shutil.rmtree(directorio, ignore_errors=True)
            spy.assert_not_called()
            self.assertIs(paquete._BINARIO_PUENTE, falso)

    def test_sin_binario_da_el_mensaje_claro_y_no_toca_nada(self):
        with tempfile.TemporaryDirectory(prefix="binario-una-vez-") as temporal:
            falto = Path(temporal) / "target" / "debug" / "relay"
            self.assertFalse(falto.is_file())
            with mock.patch.object(helper, "BINARIO", falto), \
                 mock.patch.object(helper.subprocess, "run",
                                   side_effect=AssertionError("cargo")) as cargo, \
                 mock.patch.object(helper.shutil, "copy2",
                                   side_effect=AssertionError("copia")) as copia, \
                 mock.patch.object(helper.os, "replace",
                                   side_effect=AssertionError("replace")) as reemplaza, \
                 mock.patch.object(helper.fcntl, "flock",
                                   side_effect=AssertionError("flock")) as candado, \
                 mock.patch.object(helper.build_cache, "entorno",
                                   side_effect=AssertionError("entorno")) as entorno:
                with self.assertRaises(RuntimeError) as fallo:
                    helper.verificar_binario()
            self.assertEqual(str(fallo.exception), MENSAJE)
            cargo.assert_not_called()
            copia.assert_not_called()
            reemplaza.assert_not_called()
            candado.assert_not_called()
            entorno.assert_not_called()
            self.assertFalse(falto.exists())

    def test_con_binario_presente_no_hace_es_mas_alla_de_is_file(self):
        with tempfile.TemporaryDirectory(prefix="binario-una-vez-") as temporal:
            presente = Path(temporal) / "relay"
            presente.write_text("binario de prueba\n", encoding="utf-8")
            real_is_file = Path.is_file
            with mock.patch.object(helper, "BINARIO", presente), \
                 mock.patch.object(Path, "is_file", autospec=True,
                                   side_effect=real_is_file) as es_archivo, \
                 mock.patch.object(helper.subprocess, "run",
                                   side_effect=AssertionError("cargo")) as cargo, \
                 mock.patch.object(helper.shutil, "copy2",
                                   side_effect=AssertionError("copia")) as copia, \
                 mock.patch.object(helper.os, "replace",
                                   side_effect=AssertionError("replace")) as reemplaza, \
                 mock.patch.object(helper.fcntl, "flock",
                                   side_effect=AssertionError("flock")) as candado, \
                 mock.patch.object(helper.build_cache, "entorno",
                                   side_effect=AssertionError("entorno")) as entorno:
                self.assertEqual(helper.asegurar_binario(), presente)
            self.assertGreater(es_archivo.call_count, 0)
            cargo.assert_not_called()
            copia.assert_not_called()
            reemplaza.assert_not_called()
            candado.assert_not_called()
            entorno.assert_not_called()

    def test_gate_prepara_el_binario_antes_de_repartir_los_workers(self):
        especificacion = importlib.util.spec_from_file_location(
            "python_unittest_gate", ADAPTER)
        adapter = importlib.util.module_from_spec(especificacion)
        sys.modules[especificacion.name] = adapter
        especificacion.loader.exec_module(adapter)
        with tempfile.TemporaryDirectory(prefix="binario-una-vez-") as temporal:
            paquete = Path(temporal) / "tests"
            paquete.mkdir()
            (paquete / "binario_relay.py").write_text("# helper\n", encoding="utf-8")
            sin_helper = Path(temporal) / "muestra"
            sin_helper.mkdir()
            with mock.patch.object(adapter.subprocess, "run") as correr:
                adapter._asegurar_binario(["discover", "-s", str(sin_helper)])
                correr.assert_not_called()
                adapter._asegurar_binario(["discover", "-s", str(paquete)])
            self.assertEqual(correr.call_count, 1)
            self.assertEqual(correr.call_args.args[0],
                             [sys.executable, str(paquete / "binario_relay.py")])
            self.assertIn("check", correr.call_args.kwargs)
            self.assertIn("timeout", correr.call_args.kwargs)

    def test_afectados_encuentra_el_helper_desde_un_modulo_anidado(self):
        """`afectados` pasa scripts/tests/unit/x/test_y.py: el helper está arriba."""
        especificacion = importlib.util.spec_from_file_location(
            "python_unittest_gate_afectados", ADAPTER)
        adapter = importlib.util.module_from_spec(especificacion)
        sys.modules[especificacion.name] = adapter
        especificacion.loader.exec_module(adapter)
        with tempfile.TemporaryDirectory(prefix="binario-afectados-") as temporal:
            paquete = Path(temporal) / "tests"
            anidado = paquete / "unit" / "x"
            anidado.mkdir(parents=True)
            (paquete / "binario_relay.py").write_text("# helper\n", encoding="utf-8")
            for carpeta in (paquete, paquete / "unit", anidado):
                (carpeta / "__init__.py").write_text("", encoding="utf-8")
            modulo = anidado / "test_y.py"
            modulo.write_text("", encoding="utf-8")
            suelto = Path(temporal) / "suelto"
            suelto.mkdir()
            (suelto / "test_z.py").write_text("", encoding="utf-8")
            with mock.patch.object(adapter.subprocess, "run") as correr:
                adapter._asegurar_binario([str(suelto / "test_z.py")])
                correr.assert_not_called()
                adapter._asegurar_binario([str(modulo)])
            self.assertEqual(correr.call_count, 1)
            self.assertEqual(correr.call_args.args[0],
                             [sys.executable, str(paquete / "binario_relay.py")])


class BinarioFrescoTest(unittest.TestCase):
    """BINARIO-FRESCO criterion 1: a stale binary is rebuilt, not reused.

    In-memory doubles, no real cargo: the fake build leaves a fresh binary in
    the cache and `asegurar` copies it into the tree. Without the fix,
    `asegurar` returns the stale one by existence and never compiles (fails);
    with it, it recompiles (passes). Criterion 2 (fresh wins, R4 intact) is
    covered by `test_con_binario_presente_no_hace_es_mas_alla_de_is_file`.
    """

    def test_stale_is_rebuilt(self):
        with tempfile.TemporaryDirectory(prefix="binary-fresh-") as tmp:
            root = Path(tmp)
            stale = root / "relay"
            stale.write_bytes(b"stale relay")
            earlier = min(f.stat().st_mtime
                          for f in (helper.REPO / "crates").rglob("*")
                          if f.is_file()) - 1
            os.utime(stale, (earlier, earlier))
            dest = root / "cache"

            def fake_build(*args, **kwargs):
                output = dest / "debug" / "relay"
                output.parent.mkdir(parents=True, exist_ok=True)
                output.write_bytes(b"fresh relay")

            with mock.patch.object(helper, "BINARIO", stale), \
                 mock.patch.object(helper.build_cache, "entorno",
                                   return_value={helper.build_cache.ENV: str(dest)}), \
                 mock.patch.object(helper.subprocess, "run",
                                   side_effect=fake_build) as cargo:
                self.assertEqual(helper.asegurar_binario(), stale)
            cargo.assert_called_once()
            self.assertEqual(stale.read_bytes(), b"fresh relay")

    def test_fresh_does_not_rebuild(self):
        with tempfile.TemporaryDirectory(prefix="binary-fresh-") as tmp:
            fresh = Path(tmp) / "relay"
            fresh.write_bytes(b"fresh relay")
            with mock.patch.object(helper, "BINARIO", fresh), \
                 mock.patch.object(helper.subprocess, "run",
                                   side_effect=AssertionError("cargo")) as cargo:
                self.assertEqual(helper.asegurar_binario(), fresh)
            cargo.assert_not_called()


if __name__ == "__main__":
    unittest.main()
