#!/usr/bin/env python3
"""Candados de FONDO-SOLO-SKILL: el job del fondo nunca apunta a un worktree.

Rojo sin el fix: `instala_fondo` escribe el plist real apuntando al
`barrido.py` del checkout que lo llama, y al reescribir borra las
EnvironmentVariables del plist anterior (p. ej. SCRUM_SELF_HOSTED).
"""
import contextlib
import glob
import io
import os
import plistlib
import re
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import core.projects as proyectos  # noqa: E402
import dist.install as install  # noqa: E402
from core import paths as _paths  # noqa: E402 -- fuente real del módulo movido

CANDADO_GLOBAL = True  # recorre scripts/tests; el gate incremental lo corre siempre
ETIQUETA = proyectos.ETIQUETA_FONDO


class SoloSkillTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.casa = os.path.join(self.tmp.name, "casa")
        self.agentes = os.path.join(self.casa, "Library", "LaunchAgents")
        os.makedirs(self.agentes)
        self.plist = os.path.join(self.agentes, ETIQUETA + ".plist")
        self.llamadas = []
        self.skill = os.path.join(self.casa, "skill")

    def _real_simulado(self):
        """HOME temporal: el 'real' del test es este temp, nunca el del dueño."""
        return mock.patch.dict(os.environ, {"HOME": self.casa})

    def test_copia_fuera_de_la_skill_rechaza_el_plist_real(self):
        relay_py = os.path.realpath(os.path.join(str(_paths.SCRIPTS), "cli/relay.py"))
        con_skill = {"SCRUM_SKILL": self.skill}
        with (self._real_simulado(), mock.patch.dict(os.environ, con_skill)):
            skill = os.path.realpath(str(install.skill_dir()))
            with self.assertRaises(ValueError) as ctx:
                proyectos.instala_fondo(ejecuta=self.llamadas.append,
                                        casa=self.casa)
        mensaje = str(ctx.exception)
        self.assertIn(self.plist, mensaje)
        self.assertIn(relay_py, mensaje)
        self.assertIn(skill, mensaje)
        self.assertFalse(os.path.exists(self.plist))
        self.assertEqual(self.llamadas, [])

    def test_rechazo_no_toca_un_plist_previo_ni_llama_launchctl(self):
        anterior = "plist anterior intacto"
        with open(self.plist, "w", encoding="utf-8") as f:
            f.write(anterior)
        with (self._real_simulado(),
              mock.patch.object(proyectos.subprocess, "run",
                                side_effect=AssertionError("launchctl real"))):
            with self.assertRaises(ValueError):
                proyectos.instala_fondo(ejecuta=self.llamadas.append,
                                        casa=self.casa)
        with open(self.plist, encoding="utf-8") as f:
            self.assertEqual(f.read(), anterior)
        self.assertEqual(self.llamadas, [])

    def test_desde_la_skill_si_instala(self):
        skill = os.path.join(self.casa, "skill")
        os.makedirs(os.path.join(skill, "scripts"))
        relay_py = os.path.join(skill, "scripts", "cli/relay.py")
        with open(relay_py, "w", encoding="utf-8") as f:
            f.write("# relay de la skill\n")
        fuente = os.path.join(skill, "scripts", "core/projects.py")
        with (self._real_simulado(),
              mock.patch.dict(os.environ, {"SCRUM_SKILL": skill}),
              mock.patch.object(_paths, "SCRIPTS", os.path.dirname(fuente))):
            destino = proyectos.instala_fondo(ejecuta=self.llamadas.append,
                                              casa=self.casa)
        self.assertEqual(destino, self.plist)
        with open(self.plist, "rb") as f:
            datos = plistlib.load(f)
        self.assertEqual(datos["ProgramArguments"][-3], relay_py)
        self.assertEqual(datos["ProgramArguments"][-2], "barrido")
        self.assertEqual(self.llamadas[-1], ["launchctl", "load", "-w", destino])

    def test_reinstalar_conserva_environment_variables(self):
        with open(self.plist, "wb") as f:
            plistlib.dump({"Label": ETIQUETA,
                           "EnvironmentVariables": {
                               "SCRUM_SELF_HOSTED": "/checkout/autorizado",
                               "OTRA": "valor & <raro>",
                               "PATH": "/ruta/vieja"}}, f)
        with (mock.patch.dict(os.environ, {"PATH": "/bin:/usr/bin"}),
              contextlib.redirect_stderr(io.StringIO())):
            proyectos.instala_fondo(agentes=self.agentes,
                                    ejecuta=self.llamadas.append, casa=self.casa)
        with open(self.plist, "rb") as f:
            datos = plistlib.load(f)
        entorno = datos["EnvironmentVariables"]
        self.assertEqual(entorno["SCRUM_SELF_HOSTED"], "/checkout/autorizado")
        self.assertEqual(entorno["OTRA"], "valor & <raro>")
        self.assertEqual(entorno["PATH"], "/bin:/usr/bin")
        self.assertEqual(datos["ProgramArguments"][-1], "--fondo")
        self.assertEqual(self.llamadas[-1], ["launchctl", "load", "-w", self.plist])


class AislamientoDeTestsTest(unittest.TestCase):
    def test_toda_llamada_a_instalar_pasa_doble_de_ejecuta(self):
        """Ningún test de scripts/tests puede llamar launchctl de verdad."""
        vistos = 0
        for ruta in sorted(glob.glob(os.path.join(HERE, "**", "*.py"), recursive=True)):
            with open(ruta, encoding="utf-8") as f:
                src = f.read()
            for m in re.finditer(
                    r"\b(?:instala_fondo|instalar_para|instala_barrido)\s*\(", src):
                i = m.end()
                profundidad = 1
                while i < len(src) and profundidad:
                    profundidad += (src[i] == "(") - (src[i] == ")")
                    i += 1
                llamada = src[m.end():i - 1]
                self.assertIn("ejecuta=", llamada,
                              f"{os.path.basename(ruta)}: llamada sin doble")
                vistos += 1
        self.assertGreaterEqual(vistos, 1)


if __name__ == "__main__":
    unittest.main()
