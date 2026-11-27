#!/usr/bin/env python3
"""AFECTADOS-DEL-ARBOL: la selección de la entrega carga los tests del árbol bajo prueba.

2026-11-26 (G-789): `afectados` cargaba los stems con `loadTestsFromNames`, que
los busca en `sys.path`. Ahí no estaba el `--dir` del checkout sino el
`scripts/tests` de la skill instalada, que agregaba el `sitecustomize` del
cronómetro al importar su fuente. Un módulo de test nuevo de la PR daba
`ModuleNotFoundError` y los demás corrían la copia de la skill, con su
`gestion`, no la del head.

Candados (en proceso, sin subprocesos):
- `afectados` carga cada stem desde `--dir` del cwd aunque `sys.path` traiga
  otro árbol que tapa un módulo y no tiene el nuevo;
- el `sitecustomize` del puente deja `sys.path` y `sys.modules` como estaban.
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
sys.path.insert(0, str(SCRIPTS / "tests"))
import python_unittest  # noqa: E402
import worktree_fixture  # noqa: E402

_PASA = "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self):\n        pass\n"
_FALLA = "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self):\n        self.fail('árbol ajeno')\n"


class AfectadosDelArbolTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.raiz = Path(tmp.name).resolve()
        for nombre in ("test_ada_nuevo", "test_ada_viejo", "modulo_ada_fuente"):
            self.addCleanup(sys.modules.pop, nombre, None)
        camino = list(sys.path)
        self.addCleanup(sys.path.__setitem__, slice(None), camino)

    def test_afectados_carga_el_modulo_nuevo_desde_el_dir_del_arbol(self):
        ajeno = self.raiz / "ajeno"
        ajeno.mkdir()
        (ajeno / "test_ada_viejo.py").write_text(_FALLA, encoding="utf-8")
        arbol = self.raiz / "arbol"
        tests = arbol / "scripts" / "tests"
        tests.mkdir(parents=True)
        (tests / "test_ada_viejo.py").write_text(_PASA, encoding="utf-8")
        (tests / "test_ada_nuevo.py").write_text(_PASA, encoding="utf-8")
        sys.path.insert(0, str(ajeno))
        previo = os.getcwd()
        os.chdir(arbol)
        self.addCleanup(os.chdir, previo)
        with patch.object(python_unittest, "_modulos_afectados",
                          return_value=(["test_ada_nuevo", "test_ada_viejo"], None)), \
             contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            codigo = python_unittest._main(["afectados", "--junit", "junit.xml",
                                            "--base", "b", "--head", "h"])
        xml = (arbol / "junit.xml").read_text(encoding="utf-8")
        self.assertEqual(codigo, 0, xml)
        self.assertIn('tests="2"', xml)

    def test_puente_del_cronometro_no_deja_su_arbol_en_los_imports(self):
        fuente = self.raiz / "skill" / "scripts" / "tests" / "fixture_ada.py"
        fuente.parent.mkdir(parents=True)
        (fuente.parent.parent / "modulo_ada_fuente.py").write_text("", encoding="utf-8")
        fuente.write_text(
            "import sys\nfrom pathlib import Path\n"
            "sys.path.insert(0, str(Path(__file__).resolve().parents[1]))\n"
            "import modulo_ada_fuente\n"
            "def instalar_cronometro(ruta):\n    pass\n", encoding="utf-8")
        camino = list(sys.path)
        with patch.dict(os.environ, {"SCRUM_TEST_DURACIONES": str(self.raiz / "d.jsonl"),
                                     "SCRUM_TEST_FUENTE_CRONOMETRO": str(fuente)}):
            exec(compile(worktree_fixture._SITECUSTOMIZE, "sitecustomize", "exec"), {})
        self.assertEqual(sys.path, camino)
        self.assertNotIn("modulo_ada_fuente", sys.modules)


if __name__ == "__main__":
    unittest.main()
