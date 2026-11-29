#!/usr/bin/env python3
"""Candados de FONDO-PATH: el plist del fondo hereda el PATH de quien instala.

Rojo sin el fix: el PATH fijo del plist no contiene el directorio con node que
trae quien instala, y los gates del fondo fallan sin causa en el codigo (G-247).
"""
import contextlib
import io
import os
import plistlib
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../../.."))
sys.path.insert(0, os.path.join(HERE, "../../../../adapters/opencode"))
CANDADO_GLOBAL = True  # recorre el árbol; el gate incremental lo corre siempre
import proyectos  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

RAIZ = os.path.realpath(os.path.join(HERE, "..", "..", "..", ".."))
CLAVE_PATH = "<key>PATH" + "</key>"  # el test no escribe la clave literal


def _ejecutable(ruta):
    with open(ruta, "w", encoding="utf-8") as f:
        f.write("#!/bin/sh\nexit 0\n")
    os.chmod(ruta, 0o755)


class PathHeredadoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.bin_node = os.path.join(self.tmp.name, "con-node")
        os.makedirs(self.bin_node)
        _ejecutable(os.path.join(self.bin_node, "node"))
        self.viejo_path = os.environ.get("PATH")

    def tearDown(self):
        if self.viejo_path is None:
            os.environ.pop("PATH", None)
        else:
            os.environ["PATH"] = self.viejo_path

    def _path_plist(self):
        texto = proyectos.texto_plist_fondo(
            python="/usr/bin/python3", barrido_py="/skill/scripts/barrido.py",
            casa=self.tmp.name)
        datos = plistlib.loads(texto.encode("utf-8"))
        return datos["EnvironmentVariables"]["PATH"].split(":")

    def test_plist_contiene_el_directorio_con_node(self):
        # Rojo sin el fix: el plist escribia una lista fija sin este directorio.
        with mock.patch.dict(os.environ,
                             {"PATH": self.bin_node + ":" + (self.viejo_path or "")}):
            partes = self._path_plist()
        self.assertIn(self.bin_node, partes)

    def test_entradas_inexistentes_no_aparecen(self):
        inexistente = os.path.join(self.tmp.name, "no-existe")
        with mock.patch.dict(os.environ,
                             {"PATH": inexistente + ":" + self.bin_node}):
            partes = self._path_plist()
        self.assertIn(self.bin_node, partes)
        self.assertNotIn(inexistente, partes)


class ConstructorUnicoTest(unittest.TestCase):
    def test_solo_un_py_escribe_la_clave_path(self):
        con_clave = []
        for raiz, dirs, archivos in os.walk(RAIZ):
            dirs[:] = [d for d in dirs if d not in
                       (".git", "__pycache__", "node_modules", ".codegraph")]
            for nombre in archivos:
                if not nombre.endswith(".py"):
                    continue
                ruta = os.path.join(raiz, nombre)
                with open(ruta, encoding="utf-8") as f:
                    if CLAVE_PATH in f.read():
                        con_clave.append(os.path.relpath(ruta, RAIZ))
        self.assertEqual(sorted(con_clave), [os.path.relpath(script("proyectos"), RAIZ)])


class AvisoPathTest(unittest.TestCase):
    def test_la_instalacion_aviso_sin_node_ni_git_y_no_falla(self):
        with tempfile.TemporaryDirectory() as vacio:
            with tempfile.TemporaryDirectory() as con_herramientas:
                _ejecutable(os.path.join(con_herramientas, "node"))
                _ejecutable(os.path.join(con_herramientas, "git"))
                self.assertEqual(
                    proyectos.aviso_path_incompleto(path=con_herramientas), "")

            with tempfile.TemporaryDirectory() as agentes:
                llamadas = []
                err = io.StringIO()
                with (mock.patch.dict(os.environ, {"PATH": vacio}),
                      contextlib.redirect_stderr(err)):
                    destino = proyectos.instala_fondo(
                        agentes=agentes, ejecuta=llamadas.append, casa=vacio)
                self.assertTrue(os.path.isfile(destino))
                self.assertEqual(llamadas[-1], ["launchctl", "load", "-w", destino])
                aviso = err.getvalue()
                self.assertEqual(len(aviso.splitlines()), 1)
                self.assertIn("aviso:", aviso)
                self.assertIn("node", aviso)
                self.assertIn("git", aviso)


if __name__ == "__main__":
    unittest.main()
