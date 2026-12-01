#!/usr/bin/env python3
"""CANDADOS-EN-ENTREGA: `afectados` corre siempre los candados del árbol.

Los dos PRs que pasaron verde la entrega y rojo el merge (G-2225 y G-2236)
cambiaron `messaging/x.py`, que ningún test importa: el candado global no
entraba en la selección. Todo con `git` doble y un proyecto temporal; sin
procesos git reales ni red.

Cada caso rojo falla por aserción sobre el resultado esperado, no por excepción
ni por error de import: sobre el adapter de antes la selección sale vacía.
"""
import contextlib
import importlib.util as _ilu
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[3]
# Bajo `unit/` no se toca `sys.path` (test_reglas_tests): se carga por ruta.
_ESP = _ilu.spec_from_file_location(
    "python_unittest_candados", SCRIPTS.parent / "adapters" / "gate" / "python_unittest.py")
python_unittest = _ilu.module_from_spec(_ESP)
_ESP.loader.exec_module(python_unittest)

_FALLA = ("import unittest\n"
          "class Candado(unittest.TestCase):\n"
          "    def test_arbol_cambio(self):\n"
          "        self.fail('candado del arbol')\n")


def _git_doble(arbol, cambiado):
    """`diff`, `ls-tree` y un solo `cat-file --batch`, como en la selección real."""

    def falso_run(cmd, **kw):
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

    return falso_run


class CandadosEnEntregaTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.proyecto = Path(temporal.name).resolve()
        self.modulos = ("test_candado", "test_x")
        for nombre in self.modulos:
            self.addCleanup(sys.modules.pop, nombre, None)
        camino = list(sys.path)
        self.addCleanup(sys.path.__setitem__, slice(None), camino)
        self.adapter = python_unittest
        previo = os.getcwd()
        self.addCleanup(os.chdir, previo)

    def config(self, siempre):
        (self.proyecto / ".agent-relay").mkdir(exist_ok=True)
        (self.proyecto / ".agent-relay" / "proyecto.toml").write_text(
            "gate_siempre = [" + ", ".join(f'"{r}"' for r in siempre) + "]\n",
            encoding="utf-8")

    def seleccion(self, arbol, cambiado):
        with patch.object(self.adapter.subprocess, "run",
                          side_effect=_git_doble(arbol, cambiado)):
            return self.adapter._modulos_afectados(str(self.proyecto), "b", "h", "scripts/tests")

    def correr_afectados(self, arbol, cambiado):
        for ruta, contenido in arbol.items():
            destino = self.proyecto / ruta
            destino.parent.mkdir(parents=True, exist_ok=True)
            destino.write_text(contenido, encoding="utf-8")
        os.chdir(self.proyecto)
        salida, errores = io.StringIO(), io.StringIO()
        with patch.object(self.adapter.subprocess, "run",
                          side_effect=_git_doble(arbol, cambiado)), \
             patch.object(self.adapter, "_resolver_workers", return_value=1), \
             contextlib.redirect_stdout(salida), contextlib.redirect_stderr(errores):
            codigo = self.adapter._afectados(
                ["--junit", "junit.xml", "--base", "b", "--head", "h"])
        junit = self.proyecto / "junit.xml"
        xml = junit.read_text() if junit.is_file() else ""
        return codigo, salida.getvalue(), errores.getvalue(), xml

    def test_cambio_sin_importado_rompe_candado_del_arbol(self):
        self.config(["scripts/tests/test_candado.py"])
        arbol = {"scripts/tests/test_candado.py": _FALLA,
                 "scripts/messaging/x.py": "VALOR = 1\n"}
        self.assertEqual(self.seleccion(arbol, "scripts/messaging/x.py\n"), (["test_candado"], None))
        codigo, _salida, _errores, xml = self.correr_afectados(arbol, "scripts/messaging/x.py\n")
        self.assertEqual(codigo, 1)
        self.assertIn('failure', xml)

    def test_sin_gate_siempre_la_seleccion_es_la_de_siempre(self):
        arbol = {"scripts/tests/test_x.py": "import x\n",
                 "scripts/messaging/x.py": "VALOR = 1\n"}
        self.assertEqual(self.seleccion(arbol, "scripts/messaging/x.py\n"), (["test_x"], None))

    def test_ruta_inexistente_deja_gate_rojo_con_el_mensaje(self):
        self.config(["scripts/tests/no_existe.py"])
        arbol = {"scripts/messaging/x.py": "VALOR = 1\n"}
        codigo, _salida, errores, _xml = self.correr_afectados(arbol, "scripts/messaging/x.py\n")
        self.assertEqual(codigo, 2)
        self.assertIn("gate_siempre: ruta inexistente scripts/tests/no_existe.py", errores)

    def test_ruta_ya_elegida_no_se_duplica(self):
        self.config(["scripts/tests/test_x.py"])
        arbol = {"scripts/tests/test_x.py": "import x\n",
                 "scripts/messaging/x.py": "VALOR = 1\n"}
        self.assertEqual(self.seleccion(arbol, "scripts/messaging/x.py\n"), (["test_x"], None))


if __name__ == "__main__":
    unittest.main()
