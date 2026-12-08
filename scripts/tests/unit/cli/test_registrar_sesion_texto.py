"""REGISTRAR-SESION-TEXTO: `registrar --sesion` guarda el id entero.

Unitario: gestión y repo temporales, sin git ni subprocesos. El turno se dobla:
lo que importa es el valor que cmd_registrar pasa al registro de sesiones.
"""
import contextlib
import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import core.session_archive as archivo_sesiones  # noqa: E402
import cli.relay as relay  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

_ROLES = ('[roles.po]\nbuzon = "PO"\n'
          '[roles.tecnica]\nbuzon = "claude"\n')


class RegistrarSesionTextoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.repo = self.base / "repo"
        self.gestion = self.base / "gestion"
        (self.repo / ".agent-relay").mkdir(parents=True, exist_ok=True)
        (self.gestion / "inbox").mkdir(parents=True)
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "gate de prueba"\n',
            encoding="utf-8")
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES, encoding="utf-8")
        relay.generar(self.repo)
        parche = mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "claude"},
                                 clear=False)
        parche.start()
        self.addCleanup(parche.stop)

    def registrar(self, argv, turno=None):
        salida, error = io.StringIO(), io.StringIO()
        with mock.patch.object(relay, "sesion_turno", return_value=turno), \
             contextlib.redirect_stdout(salida), contextlib.redirect_stderr(error):
            try:
                rc = relay.main(["registrar", "--rol", "dev", str(self.repo), *argv])
            except IndexError as exc:
                # Sobre la base sin el fix, `sesion[1]` revienta con un id de un
                # carácter. Convertirlo en rc/texto deja el rojo como fallo de
                # aserción (mensaje nuevo ausente), no como ERROR de carga.
                rc = 1
                print("%s: %s" % (type(exc).__name__, exc), file=error)
        return rc, salida.getvalue(), error.getvalue()

    def test_sesion_explicita_guarda_el_id_completo(self):
        rc, _, error = self.registrar(["--sesion", "abc-123"])
        self.assertEqual((rc, error), (0, ""))
        filas = archivo_sesiones.registrados(self.gestion)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["sesion"], "abc-123")
        self.assertIsNone(filas[0]["harness"])

    def test_id_de_un_caracter_se_rechaza(self):
        rc, _, error = self.registrar(["--sesion", "b"])
        self.assertEqual(rc, 1)
        self.assertIn("id de sesión de un solo carácter", error)
        self.assertEqual(archivo_sesiones.registrados(self.gestion), [])

    def test_sin_sesion_explicita_sigue_tomando_el_turno(self):
        rc, _, error = self.registrar([], turno=("opencode", "ses-del-turno"))
        self.assertEqual((rc, error), (0, ""))
        filas = archivo_sesiones.registrados(self.gestion)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["sesion"], "ses-del-turno")
        self.assertEqual(filas[0]["harness"], "opencode")

    def test_keeps_own_mailbox_instead_of_registering_env(self):
        archivo_sesiones.registrar(self.gestion, rol="pm", hash="v",
                                   buzon="PM-x", sesion="ses-own")
        (self.gestion / "inbox" / ".pm-sessions.json").write_text(
            json.dumps({"PM-z": {"harness": "opencode", "id": "ses-map"}}),
            encoding="utf-8")
        rc, _, error = self.registrar(["--rol", "pm", "--sesion", "ses-own"])
        self.assertEqual((rc, error), (0, ""))
        propia = next(f for f in archivo_sesiones.registrados(self.gestion)
                      if f.get("sesion") == "ses-own")
        self.assertEqual(propia["buzon"], "PM-x")
        rc, _, error = self.registrar(["--rol", "pm", "--sesion", "ses-own",
                                       "--buzon", "PM-y"])
        self.assertEqual((rc, error), (0, ""))
        propia = next(f for f in archivo_sesiones.registrados(self.gestion)
                      if f.get("sesion") == "ses-own")
        self.assertEqual(propia["buzon"], "PM-y")
        rc, _, error = self.registrar(["--rol", "pm", "--sesion", "ses-map"])
        self.assertEqual((rc, error), (0, ""))
        mapa = next(f for f in archivo_sesiones.registrados(self.gestion)
                    if f.get("sesion") == "ses-map")
        self.assertEqual(mapa["buzon"], "PM-z")
        rc, _, error = self.registrar(["--rol", "pm", "--sesion", "ses-fresh"])
        self.assertEqual((rc, error), (0, ""))
        fresh = next(f for f in archivo_sesiones.registrados(self.gestion)
                     if f.get("sesion") == "ses-fresh")
        self.assertNotEqual(fresh["buzon"], "claude")
        self.assertIsNone(fresh["buzon"])
