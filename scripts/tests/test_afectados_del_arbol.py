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
from types import SimpleNamespace
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS.parent / "adapters" / "gate"))
sys.path.insert(0, str(SCRIPTS / "tests"))
import python_unittest  # noqa: E402
import worktree_fixture  # noqa: E402

_PASA = "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self):\n        pass\n"
_FALLA = "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self):\n        self.fail('árbol ajeno')\n"


def _git_doble(arbol, cambiado):
    """Cuenta procesos git y sirve `diff`, `ls-tree` y un solo `cat-file --batch`."""
    procesos = []

    def falso_run(cmd, **kw):
        procesos.append(cmd)
        args = cmd[3:]
        if args[:2] == ["diff", "--name-only"]:
            return SimpleNamespace(returncode=0, stdout=cambiado, stderr="")
        if args[:3] == ["ls-tree", "-r", "--name-only"]:
            return SimpleNamespace(returncode=0, stdout="\n".join(arbol) + "\n", stderr="")
        if args[:2] == ["cat-file", "--batch"]:
            salida = bytearray()
            for linea in kw["input"].decode().splitlines():
                dato = arbol.get(linea.split(":", 1)[1])
                if dato is None:
                    salida += b"falta missing\n"
                else:
                    contenido = dato.encode()
                    salida += b"abc blob " + str(len(contenido)).encode() + b"\n" + contenido + b"\n"
            return SimpleNamespace(returncode=0, stdout=bytes(salida), stderr=b"")
        raise AssertionError(args)

    return falso_run, procesos


class SeleccionEnLoteTest(unittest.TestCase):
    """SELECCION-EN-LOTE: un solo `cat-file --batch` y submódulos de `from pkg import mod`."""

    def test_50_py_lanzan_tres_procesos_git(self):
        arbol = {"scripts/tests/__init__.py": ""}
        for i in range(48):
            arbol[f"scripts/mod_{i:02d}.py"] = "VALOR = 1\n"
        arbol["scripts/tests/test_mod_00.py"] = "import mod_00\n"
        falso_run, procesos = _git_doble(arbol, "scripts/mod_00.py\n")
        with patch.object(python_unittest.subprocess, "run", side_effect=falso_run), \
             patch.object(python_unittest, "_compartidos", return_value=set()):
            elegidos, motivo = python_unittest._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        self.assertEqual(elegidos, ["test_mod_00"])
        self.assertLessEqual(len(procesos), 3)

    def test_cambio_en_dw_entrega_elige_from_dw_import_entrega(self):
        arbol = {"scripts/worktree/delivery.py": "VALOR = 1\n",
                 "scripts/tests/test_solo.py": "from dw import entrega\n",
                 "scripts/tests/test_otro.py": "import unittest\n"}
        falso_run, procesos = _git_doble(arbol, "scripts/dw/entrega.py\n")
        with patch.object(python_unittest.subprocess, "run", side_effect=falso_run), \
             patch.object(python_unittest, "_compartidos", return_value=set()):
            elegidos, motivo = python_unittest._modulos_afectados("p", "base", "head", "scripts/tests")
        self.assertIsNone(motivo)
        self.assertEqual(elegidos, ["test_solo"])
        self.assertEqual(len([c for c in procesos if c[3:5] == ["cat-file", "--batch"]]), 1)


class ClosedOnUnreachedFilesTest(unittest.TestCase):
    """GATE-SELECCION-CERRADA: non-Python changes fail closed."""

    def select(self, arbol, cambiado):
        falso_run, _ = _git_doble(arbol, cambiado)
        with patch.object(python_unittest.subprocess, "run", side_effect=falso_run), \
             patch.object(python_unittest, "_compartidos", return_value=set()):
            return python_unittest._modulos_afectados("p", "base", "head", "scripts/tests")

    def test_js_change_selects_tests_mentioning_its_directory(self):
        arbol = {"scripts/tests/__init__.py": "",
                 "scripts/tests/test_plugin.py": 'INBOX = "adapters/opencode/inbox.js"\n',
                 "scripts/tests/test_join.py": 'P = os.path.join("adapters", "opencode", "x.js")\n',
                 "scripts/tests/test_other.py": "import unittest\n"}
        elegidos, motivo = self.select(arbol, "adapters/opencode/x.js\n")
        self.assertIsNone(motivo)
        self.assertIn("test_plugin", elegidos)
        self.assertIn("test_join", elegidos)
        self.assertNotIn("test_other", elegidos)

    def test_unmentioned_non_python_change_signals_full_suite(self):
        arbol = {"scripts/tests/__init__.py": "",
                 "scripts/tests/test_a.py": "import unittest\n"}
        elegidos, motivo = self.select(arbol, "adapters/claude/y.js\n")
        self.assertIsNone(elegidos)
        self.assertIn("adapters/claude/y.js", motivo or "")
        with patch.object(python_unittest, "_modulos_afectados",
                          return_value=(None, motivo)), \
             patch.object(python_unittest, "_correr", return_value=0) as correr, \
             contextlib.redirect_stdout(io.StringIO()):
            codigo = python_unittest._afectados(
                ["--junit", "j.xml", "--base", "b", "--head", "h", "--dir", "scripts/tests"])
        self.assertEqual(codigo, 0)
        argv = correr.call_args.args[0]
        self.assertIn("discover", argv)
        self.assertIn("scripts/tests", argv)

    def test_markdown_only_change_keeps_current_behavior(self):
        arbol = {"scripts/tests/__init__.py": "",
                 "scripts/tests/test_a.py": "import unittest\n"}
        elegidos, motivo = self.select(arbol, "README.md\n")
        self.assertIsNone(motivo)
        self.assertEqual(elegidos, [])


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
        # `_afectados` pide `--workers auto` y `_resolver_workers` lanza
        # `carga.py workers` por subprocess: en este test unitario se dobla para
        # que la selección siga corriendo en proceso (protocolo-tests, sin quitar
        # el candado ni agregar líneas a procesos_permitidos.txt).
        with patch.object(python_unittest, "_modulos_afectados",
                          return_value=(["test_ada_nuevo", "test_ada_viejo"], None)), \
             patch.object(python_unittest, "_resolver_workers", return_value=1), \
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
