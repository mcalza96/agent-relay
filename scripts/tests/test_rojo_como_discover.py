#!/usr/bin/env python3
"""ROJO-COMO-DISCOVER: `rojo` carga cada test como lo carga el gate canónico.

2026-11-26 (M-4287): `rojo scripts/tests/test_x.py` importaba
`scripts.tests.test_x`, que ejecuta `scripts/tests/__init__.py`; ese paquete
importa `gestion`, imposible desde la raíz, y toda PR que tocara tests quedaba
rechazada en registrar-pr. El gate (`discover -s scripts/tests`) nunca ejecuta
ese `__init__`.

Candado (en proceso, sin subprocesos): un `__init__.py` que revienta al
importarse no afecta a `rojo`, y el test corre y deja su JUnit.
"""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS.parent / "adapters" / "gate"))
import python_unittest  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


class RojoComoDiscoverTest(unittest.TestCase):
    def test_init_del_paquete_de_tests_no_se_ejecuta(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        raiz = Path(tmp.name)
        config_local(raiz).write_text('junit = "junit.xml"\n', encoding="utf-8")
        carpeta = raiz / "pkg_rcd" / "tests"
        carpeta.mkdir(parents=True)
        (raiz / "pkg_rcd" / "__init__.py").write_text("", encoding="utf-8")
        (carpeta / "__init__.py").write_text("import modulo_que_no_existe_rcd\n", encoding="utf-8")
        (carpeta / "test_rcd_pasa.py").write_text(
            "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self):\n        pass\n",
            encoding="utf-8")
        self.addCleanup(sys.modules.pop, "test_rcd_pasa", None)
        previo = os.getcwd()
        os.chdir(raiz)
        self.addCleanup(os.chdir, previo)
        with patch.dict(os.environ, {"PYTHONPATH": ""}), \
             contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            codigo = python_unittest._main(["rojo", "pkg_rcd/tests/test_rcd_pasa.py"])
        self.assertEqual(codigo, 0)
        self.assertIn('tests="1"', (raiz / "junit.xml").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
