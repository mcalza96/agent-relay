"""Split de test_wake.py por módulo de producción: tests movidos con texto idéntico."""
import datetime
import fcntl
import io
import json
import os
import plistlib
import sqlite3
import sys
import tempfile
import time
import unittest
from contextlib import redirect_stderr, redirect_stdout
from functools import partial
from unittest import mock
from integracion import salta_en_rapido

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "../../adapters/opencode"))
import sweep.sweep as barrido  # noqa: E402
import core.projects as proyectos  # noqa: E402
import types  # noqa: E402
import core.thresholds as umbrales  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import cli.wake as wake  # noqa: E402
import wakeup.wake_loop as wake_nucleo
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

# El modulo puerto opencode (R2 M-432): plist vive ahi. Se obtiene por el
# loader cacheado de wake: un solo objeto en el proceso.
puerto_opencode = wake._puerto_mod()


class BarridoInstaladoTest(unittest.TestCase):
    """FONDO-UNICO fase 1: un job por máquina; la plantilla vive en `proyectos`."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        self.casa = os.path.join(self.tmp.name, "casa")
        os.makedirs(self.casa)
        self._viejo = os.environ.get("AGENT_RELAY_DIR")
        os.environ["AGENT_RELAY_DIR"] = os.path.join(self.casa, ".agent-relay")

    def tearDown(self):
        if self._viejo is None:
            os.environ.pop("AGENT_RELAY_DIR", None)
        else:
            os.environ["AGENT_RELAY_DIR"] = self._viejo
        self.tmp.cleanup()

    def test_plist_igual_forma_que_el_job_operativo(self):
        texto = proyectos.texto_plist_fondo(python="/opt/homebrew/bin/python3",
                                          casa=self.casa)
        datos = plistlib.loads(texto.encode("utf-8"))
        self.assertEqual(datos["Label"], proyectos.ETIQUETA_FONDO)
        self.assertNotIn("StartInterval", datos)
        self.assertEqual(datos["ProgramArguments"],
                         ["/opt/homebrew/bin/python3",
                          os.path.abspath(os.path.join(os.path.dirname(__file__),
                                                       "../../scripts/relay.py")),
                          "barrido", "--fondo"])
        self.assertTrue(datos["RunAtLoad"])
        self.assertNotIn("adapters/", texto)

    def test_plist_usa_la_casa_actual_sin_rutas_fijas(self):
        with mock.patch.object(proyectos, "path_launchd", return_value="/usr/bin:/bin"):
            texto = proyectos.texto_plist_fondo(python="/opt/homebrew/bin/python3",
                                              casa="/home/otra")
        datos = plistlib.loads(texto.encode("utf-8"))
        hogar = os.path.expanduser("~")
        for clave in ("StandardOutPath", "StandardErrorPath", "WorkingDirectory"):
            self.assertNotIn(hogar, datos[clave], clave)
        self.assertNotIn(".opencode/bin", datos["EnvironmentVariables"]["PATH"])
        self.assertEqual(datos["StandardOutPath"],
                         "/home/otra/Library/Logs/relay-fondo.log")
        self.assertEqual(datos["StandardErrorPath"],
                         "/home/otra/Library/Logs/relay-fondo.log")

    def test_plist_por_defecto_usa_la_casa_actual(self):
        texto = proyectos.texto_plist_fondo(python="/opt/homebrew/bin/python3")
        self.assertIn(os.path.expanduser("~"), texto)

    def test_instala_escribe_y_carga_con_dobles(self):
        agentes = os.path.join(self.tmp.name, "LaunchAgents")
        llamadas = []
        destino = puerto_opencode._instala_barrido(self.repo, agentes=agentes,
                                       ejecuta=llamadas.append)
        self.assertEqual(destino,
                         os.path.join(agentes, "cl.jitdata.relay.fondo.plist"))
        with open(destino, encoding="utf-8") as f:
            texto = f.read()
        self.assertIn("--fondo", texto)
        self.assertIn("cl.jitdata.relay.fondo", texto)
        import core.projects as _p
        self.assertIn(os.path.realpath(self.repo), _p.leer())
        self.assertEqual(llamadas, [["launchctl", "unload", "-w", destino],
                                   ["launchctl", "load", "-w", destino]])

    def test_instala_dos_veces_sin_fallar(self):
        agentes = os.path.join(self.tmp.name, "LaunchAgents")
        llamadas = []
        primero = puerto_opencode._instala_barrido(self.repo, agentes=agentes,
                                       ejecuta=llamadas.append)
        segundo = puerto_opencode._instala_barrido(self.repo, agentes=agentes,
                                       ejecuta=llamadas.append)
        self.assertEqual(primero, segundo)
        self.assertEqual(llamadas,
                         [["launchctl", "unload", "-w", primero],
                          ["launchctl", "load", "-w", primero]] * 2)

    def test_instala_tolera_descarga_de_job_no_cargado(self):
        agentes = os.path.join(self.tmp.name, "LaunchAgents")
        llamadas = []

        def ejecuta(argv):
            llamadas.append(argv)
            if argv[1] == "unload":
                raise OSError("job no cargado")

        destino = puerto_opencode._instala_barrido(self.repo, agentes=agentes,
                                       ejecuta=ejecuta)
        self.assertEqual(llamadas, [["launchctl", "unload", "-w", destino],
                                    ["launchctl", "load", "-w", destino]])

    def test_instala_barrido_cli_deja_el_job(self):
        # La ruta pública vive en `relay wake` (P10); se prueba en proceso.
        import importlib.util
        ruta_cli = str(script("wake"))
        spec = importlib.util.spec_from_file_location("wake_cli_instala_test", ruta_cli)
        cli = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cli)
        with mock.patch.object(cli, "_puerto_mod") as pm:
            pm.return_value._instala_barrido.return_value = "/tmp/job.plist"
            with redirect_stdout(io.StringIO()) as salida:
                self.assertEqual(cli.main(["--instala-barrido", self.repo]), 0)
        instala = pm.return_value._instala_barrido
        instala.assert_called_once_with(self.repo)
        self.assertIn("/tmp/job.plist", salida.getvalue())
