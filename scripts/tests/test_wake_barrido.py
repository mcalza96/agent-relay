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
import barrido  # noqa: E402
import proyectos  # noqa: E402
import types  # noqa: E402
import umbrales  # noqa: E402
import inbox  # noqa: E402
import wake  # noqa: E402
import wake_nucleo
from core.paths import script  # noqa: E402 -- fuente real del módulo movido

# El modulo puerto opencode (R2 M-432): plist vive ahi. Se obtiene por el
# loader cacheado de wake: un solo objeto en el proceso.
puerto_opencode = wake._puerto_mod()


class BarridoCheckTest(unittest.TestCase):
    """BARRIDO-SIN-CHECK: el barrido del núcleo corre el check por cadencia y sigue si falla."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(os.path.join(self.repo, "gestion", "inbox"))
        with open(os.path.join(self.repo, ".scrum.toml"), "w") as f:
            f.write('gestion = "gestion"\n')
        self.root = wake_nucleo.mailbox_root(self.repo)

    def tearDown(self):
        self.tmp.cleanup()

    def _barrido_sin_harness(self):
        """Dobles del núcleo: ningún adapter interviene en esta prueba del check."""
        return (
            mock.patch.object(barrido.harness, "cargar",
                              return_value=types.SimpleNamespace(crear=lambda _r: object())),
            mock.patch.object(barrido.vigilar, "ciclo"),
        )

    def test_barrido_corre_el_check_en_cada_pasada_sin_duplicar(self):
        with open(os.path.join(self.root, inbox.ESTADO_CHECK), "w") as f:
            json.dump({"corte_arranque": "2026-11-19 00:00 -0300"}, f)
        inbox.send(self.root, "PO", "PM-ui", "[bloqueo] Falta la base",
                   "2026-11-19 01:00 -0300")
        ahora = datetime.datetime.fromisoformat("2026-11-19T03:00:00-03:00")
        diagnostico = partial(inbox.diagnostico, today=ahora,
                              db_path=os.path.join(self.tmp.name, "absent.db"))
        with (mock.patch.object(inbox, "diagnostico", side_effect=diagnostico),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[])):
            for _ in range(2):
                # Cada pasada es una cadencia distinta: la marca la pone
                # `barrido.check_y_archivar`, se retira para simular el ciclo.
                marca = os.path.join(self.root, barrido.BARRIDO_MARCA)
                if os.path.exists(marca):
                    os.remove(marca)
                with redirect_stdout(io.StringIO()) as salida:
                    self.assertEqual(barrido.main([self.repo]), 0)
                self.assertIn("FLAG PO: M-1 from PM-ui unread for", salida.getvalue())
                self.assertEqual([m.sender for m in inbox.messages(self.root, "claude")],
                                 ["check"])

    def test_barrido_sigue_si_el_check_falla(self):
        with (mock.patch.object(inbox, "diagnostico", side_effect=OSError("check roto")),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[]) as archivo,
              redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()) as errores):
            self.assertEqual(barrido.main([self.repo]), 0)
        self.assertIn("check roto", errores.getvalue())
        # Antes se comprobaba `wake._sweep`/`wake._reap`; con el barrido en el
        # núcleo la aserción equivalente es que el archivo sí corrió.
        # PODA-LANZAR (dueño 2026-11-26): citado 1:1 —
        #   archivo.assert_called_once_with(self.repo, tables=False)
        archivo.assert_called_once_with(self.repo, tables=True)


class BarridoEnCheckTest(unittest.TestCase):
    """EJEC-P3: `check`/`lanzar` disparan el barrido del núcleo, sin segundo despacho."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.realpath(os.path.join(self.tmp.name, "proj"))
        os.makedirs(os.path.join(self.repo, ".git"))
        os.makedirs(os.path.join(self.repo, "gestion", "inbox", ".lanzar"))
        with open(os.path.join(self.repo, ".scrum.toml"), "w") as f:
            f.write('gestion = "gestion"\n')
        with open(os.path.join(self.repo, "gestion", "inbox", ".lanzar", "log"), "w") as f:
            f.write(json.dumps({"project": self.repo}) + "\n")
        self.root = wake_nucleo.mailbox_root(self.repo)

    def tearDown(self):
        self.tmp.cleanup()

    def _assert_despecho(self, disparo):
        disparo.assert_called_once()
        argv = disparo.call_args.args[0]
        self.assertEqual(os.path.basename(argv[1]), "barrido.py")
        self.assertEqual(argv[-2:], ["--kick", self.root])

    def test_check_dispara_el_barrido_sin_programador_de_tareas(self):
        """El barrido agnóstico se desprende desde el propio `check`."""
        with (mock.patch.object(inbox, "diagnostico", return_value=([], [])),
              mock.patch.object(inbox.subprocess, "Popen") as disparo,
              redirect_stdout(io.StringIO())):
            self.assertEqual(inbox.main(["check", self.root]), 0)
        self._assert_despecho(disparo)

    def test_check_con_sin_barrido_no_dispara_la_pasada(self):
        """`--sin-barrido` evita que el check vuelva a desprender la pasada en curso."""
        with (mock.patch.object(inbox, "_kick",
                                side_effect=AssertionError("doble despacho")),
              mock.patch.object(inbox, "diagnostico", return_value=([], [])),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[]),
              redirect_stdout(io.StringIO())):
            self.assertEqual(barrido.main([self.repo]), 0)

    def test_lanzar_dispara_el_tick_suelto(self):
        prompt = os.path.join(self.tmp.name, "prompt.md")
        with open(prompt, "w", encoding="utf-8") as f:
            f.write("TO: dev-T-1\nHaz el fix.\n")
        with (mock.patch("dev_worktree.pm_line", return_value=None),
              mock.patch.object(inbox.proyectos, "suelto") as suelto,
              redirect_stdout(io.StringIO())):
            rc = inbox.main(["lanzar", self.root, "--pm", "PM-ui", "--ticket", "T-1",
                             "--prompt", prompt, "--repo", self.repo])
        self.assertEqual(rc, 0)
        suelto.assert_called_once_with("lanzar", self.root)

    def test_barrido_en_curso_no_hace_segundo_despacho(self):
        """Si otro barrido del buzón ya corre (flock tomado), el kick no corre otra pasada."""
        with (barrido._exclusivo(self.root),
              mock.patch.object(barrido, "_barrer",
                                side_effect=AssertionError("segundo despacho"))):
            self.assertEqual(barrido.kick(self.root)[-1], "otro barrido en curso, se omite este")

    def test_una_sola_pasada_por_cadencia(self):
        """Dos kicks seguidos corren una sola pasada: la cadencia la impone `check_y_archivar`."""
        with (mock.patch.object(inbox, "diagnostico", return_value=([], [])),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[]) as archivo,
              redirect_stdout(io.StringIO())):
            barrido.kick(self.root)
            barrido.kick(self.root)
        # PODA-LANZAR (dueño 2026-11-26): citado 1:1 —
        #   archivo.assert_called_once_with(self.repo, tables=False)
        archivo.assert_called_once_with(self.repo, tables=True)

    def test_sweep_reciente_omite_el_kick_sin_segundo_despacho(self):
        """Una pasada reciente deja la marca y el kick posterior no despacha otra."""
        with (mock.patch.object(inbox, "diagnostico", return_value=([], [])),
              mock.patch.object(barrido.harness, "cargar",
                                return_value=types.SimpleNamespace(crear=lambda _r: object())),
              mock.patch.object(barrido.vigilar, "ciclo"),
              mock.patch.object(barrido, "_avisar_restos", return_value=[]),
              mock.patch.object(barrido.archivar, "archive", return_value=[]) as archivo,
              redirect_stdout(io.StringIO())):
            self.assertEqual(barrido.main([self.repo]), 0)
            self.assertEqual(barrido.kick(self.root),
                             ["barrido reciente, se omite este"])
        # PODA-LANZAR (dueño 2026-11-26): citado 1:1 —
        #   archivo.assert_called_once_with(self.repo, tables=False)
        archivo.assert_called_once_with(self.repo, tables=True)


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
                                                       "../../scripts/barrido.py")),
                          "--fondo"])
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
        import proyectos as _p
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
