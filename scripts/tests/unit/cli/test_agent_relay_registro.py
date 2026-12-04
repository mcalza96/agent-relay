"""AGENT-RELAY-REGISTRO: registrar exige hash vigente; acciones y hook exigen registro.

Tests unitarios: gestión y repo temporales por parámetro, sin git ni subprocesos.
"""
import contextlib
import importlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

_TESTS = Path(__file__).resolve().parents[2]
_SCRIPTS = _TESTS.parent

import core.session_archive as archivo_sesiones  # noqa: E402
import harness as puerto  # noqa: E402 -- el escenario es sin ancestro: la identidad la da el env
import cli.relay as relay  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

_ROLES = ('[roles.po]\nbuzon = "PO"\n'
          '[roles.tecnica]\nbuzon = "claude"\n')
_SESION = "ses_privada_123"


class RegistroTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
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
        self.hash = relay.hash_archivos(self.repo)
        entorno = {"AGENT_RELAY_BUZON": "claude",
                   "AGENT_RELAY_SESION": _SESION}
        parche = mock.patch.dict(os.environ, entorno, clear=False)
        parche.start()
        self.addCleanup(parche.stop)
        # Sin ancestro harness en este escenario: la identidad propia la
        # declara el env (puertos sin reloj); el ancestro manda si existe.
        sin_harness = mock.patch.object(puerto, "sesion_actual",
                                        return_value=None)
        sin_harness.start()
        self.addCleanup(sin_harness.stop)
        self.addCleanup(self.tmp.cleanup)

    def registrar(self, rol="po", **kwargs):
        salida, error = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(salida), contextlib.redirect_stderr(error):
            rc = relay.main(["registrar", "--rol", rol, str(self.repo),
                             *[x for par in kwargs.items() for x in par]])
        return rc, salida.getvalue(), error.getvalue()

    def test_exigir_hash_rechaza_sin_carpeta_y_con_hash_viejo(self):
        self.assertEqual(relay.exigir_hash(self.repo, self.hash), self.hash)
        with self.assertRaisesRegex(ValueError, "hash viejo"):
            relay.exigir_hash(self.repo, "viejazo")
        (self.repo / ".agent-relay" / "ORG.md").unlink()
        with self.assertRaisesRegex(ValueError, "sin `.agent-relay/` vigente"):
            relay.exigir_hash(self.repo)

    def test_registrar_escribe_fila_y_visible_quita_datos_privados(self):
        rc, salida, error = self.registrar()
        self.assertEqual((rc, error), (0, ""))
        self.assertIn("registrado con hash " + self.hash, salida)
        filas = archivo_sesiones.registrados(self.gestion)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["rol"], "po")
        self.assertEqual(filas[0]["buzon"], "claude")
        self.assertEqual(filas[0]["sesion"], _SESION)
        self.assertEqual(filas[0]["hash"], self.hash)
        visibles = archivo_sesiones.visible(self.gestion)
        self.assertEqual(visibles, [{"rol": "po", "buzon": "claude",
                                     "harness": None, "hash": self.hash}])
        texto = str(visibles)
        self.assertNotIn(_SESION, texto)
        self.assertNotIn(str(self.base), texto)

    def test_solo_portavoz_y_po_pueden_registrar(self):
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-otro"}):
            rc, _, error = self.registrar()
        self.assertEqual(rc, 1)
        self.assertIn("solo el portavoz y el PO", error)
        self.assertEqual(archivo_sesiones.registrados(self.gestion), [])
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PO"}):
            rc, _, _ = self.registrar(rol="dev-x")
        self.assertEqual(rc, 0)
        self.assertEqual(archivo_sesiones.registrados(self.gestion)[0]["rol"], "dev-x")

    def test_sin_registro_no_bloquea_pero_sesion_ajena_si(self):
        self.assertIsNone(relay.exigir_registro(self.repo))
        self.registrar()
        with self.assertRaisesRegex(ValueError, "sesión no registrada") as cm:
            relay.exigir_registro(self.repo, sesion="ses_ajena", buzon="nadie")
        for paso in ("1)", "2)", "3)"):
            self.assertIn(paso, str(cm.exception))

    def test_accion_delegada_rechaza_sesion_no_registrada(self):
        self.registrar()
        llamado = []
        modulo = mock.Mock()
        modulo.main.side_effect = lambda argv: llamado.append(argv) or 0
        error = io.StringIO()
        with mock.patch.dict(os.environ, {"AGENT_RELAY_SESION": "ses_ajena"}), \
             mock.patch.object(os, "getcwd", return_value=str(self.repo)), \
             mock.patch.object(relay.skill_al_dia, "verificar", return_value=None), \
             mock.patch.object(importlib, "import_module", return_value=modulo):
            with contextlib.redirect_stderr(error):
                rc = relay.main(["inbox", "read", "PO"])
        self.assertEqual(rc, 1)
        self.assertEqual(llamado, [])
        for paso in ("1)", "2)", "3)"):
            self.assertIn(paso, error.getvalue())

    def test_trinquete_no_exige_registro(self):
        """El gate corre `relay trinquete` en un worktree temporal sin sesión."""
        import gate.ratchet as trinquete
        self.assertIs(trinquete.SIN_REGISTRO, True)

    def test_fondo_y_reconciliar_no_exigen_registro(self):
        """launchd y skill_al_dia lanzan `barrido` y `proyectos reconciliar` sin sesión:
        tras un avance de la skill el registro los rechazaba y el fondo quedaba sin pasada."""
        import core.projects as proyectos
        import sweep.sweep as barrido
        self.assertIs(proyectos.SIN_REGISTRO, True)
        self.assertIs(barrido.SIN_REGISTRO, True)

    def test_panel_no_exige_registro(self):
        """PANEL-SIN-REGISTRO: el dueño ve el panel desde su terminal sin alta."""
        self.registrar()
        llamado = []
        modulo = mock.Mock(SIN_REGISTRO=True)
        modulo.main.side_effect = lambda argv: llamado.append(argv) or 0
        with mock.patch.dict(os.environ, {"AGENT_RELAY_SESION": "ses_ajena"}), \
             mock.patch.object(os, "getcwd", return_value=str(self.repo)), \
             mock.patch.object(relay.skill_al_dia, "verificar", return_value=None), \
             mock.patch.object(importlib, "import_module", return_value=modulo):
            rc = relay.main(["panel", str(self.gestion)])
        import observe.panel as panel
        self.assertIs(panel.SIN_REGISTRO, True)
        self.assertEqual(rc, 0)
        self.assertEqual(llamado, [[str(self.gestion)]])

    def test_hash_viejo_tras_regenerar_exige_re_registro(self):
        self.registrar()
        config = self.repo / ".agent-relay" / "proyecto.toml"
        config.write_text(_ROLES + '[roles.extra]\nbuzon = "PM-extra"\n',
                          encoding="utf-8")
        relay.generar(self.repo)
        self.assertNotEqual(relay.hash_archivos(self.repo), self.hash)
        with self.assertRaisesRegex(ValueError, "hash viejo"):
            relay.exigir_registro(self.repo, sesion=_SESION, buzon="claude")
        rc, _, error = self.registrar()
        self.assertEqual((rc, error), (0, ""))
        self.assertEqual(relay.exigir_registro(self.repo, sesion=_SESION,
                                              buzon="claude"),
                         relay.hash_archivos(self.repo))

    def test_verificar_y_hook_usan_la_misma_puerta(self):
        self.registrar()
        error = io.StringIO()
        with mock.patch.dict(os.environ, {"AGENT_RELAY_SESION": "ses_ajena"}):
            with contextlib.redirect_stderr(error):
                rc = relay.cmd_verificar(mock.Mock(proyecto=str(self.repo)))
        self.assertEqual(rc, 1)
        self.assertIn("1)", error.getvalue())
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            rc = relay.cmd_verificar(mock.Mock(proyecto=str(self.repo)))
        self.assertEqual((rc, salida.getvalue()),
                         (0, "OK: sesión registrada con `.agent-relay/` vigente\n"))
        hook = (_SCRIPTS / "hooks" / "pre-commit").read_text(encoding="utf-8")
        self.assertIn("verificar", hook)
        self.assertIn("pre-commit: sesión no registrada", hook)


if __name__ == "__main__":
    unittest.main()


class GestionAjenaTest(unittest.TestCase):
    """M-4329/M-6495: la gestión de otro repo no se genera ni exige registro."""

    def setUp(self):
        RegistroTest.setUp(self)
        (self.gestion / ".agent-relay").mkdir()
        (self.gestion / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES, encoding="utf-8")
        import core.projects as proyectos
        filas = [{"repo": str(self.repo), "gestion": str(self.gestion)}]
        parche = mock.patch.object(proyectos, "lista", return_value=filas)
        parche.start()
        self.addCleanup(parche.stop)

    def test_generar_no_escribe_en_la_gestion(self):
        self.assertEqual(relay.generar(self.gestion), [])
        self.assertFalse((self.gestion / ".agent-relay" / "FLUJO.md").exists())
        self.assertEqual(relay.generar(self.repo), [])  # el repo sigue al día

    def test_gestion_con_generados_viejos_no_exige_registro(self):
        for nombre in ("FLUJO.md", "ORG.md", "README.md"):
            (self.gestion / ".agent-relay" / nombre).write_text(
                (self.repo / ".agent-relay" / nombre).read_text(encoding="utf-8"),
                encoding="utf-8")
        RegistroTest.registrar(self)  # hay filas: sin el arreglo, "otra" se rechazaría
        self.assertIsNone(relay.exigir_registro(self.gestion, sesion="otra"))
