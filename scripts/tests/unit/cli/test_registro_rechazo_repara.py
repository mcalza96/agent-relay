"""REGISTRO-RECHAZO-REPARA (relay): ningún rechazo queda en silencio.

Salida de emergencia: `[bloqueo]` al PO por (`sesión`, `hash`), sin pasar por
el guard, con el comando exacto de `relay registrar`. Dobles y temporales:
sin git, sin subprocesos. Cada test falla en main con una aserción sobre el
buzón del PO, no con una excepción.
"""
import contextlib
import importlib
import io
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import core.session_archive as archivo_sesiones  # noqa: E402
import harness as puerto  # noqa: E402 -- el escenario es sin ancestro: la identidad la da el env
import messaging.mailbox as inbox  # noqa: E402
import cli.relay as relay  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

_ROLES = ('[roles.po]\nbuzon = "PO"\n'
          '[roles.tecnica]\nbuzon = "claude"\n')
_SES = "ses_registro_rechazo_repara"


class RegistroRechazoReparaTest(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        base = Path(temporal.name)
        self.repo = base / "repo"
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        (self.repo / ".agent-relay").mkdir(parents=True, exist_ok=True)
        self.root.mkdir(parents=True)
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "gate de prueba"\n',
            encoding="utf-8")
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES, encoding="utf-8")
        relay.generar(self.repo)
        self.hash = relay.hash_archivos(self.repo)
        entorno = mock.patch.dict(os.environ, {
            "AGENT_RELAY_BUZON": "PM-x",
            "AGENT_RELAY_SESION": _SES,
        }, clear=False)
        entorno.start()
        self.addCleanup(entorno.stop)
        # Sin ancestro harness en este escenario: la identidad propia la
        # declara el env (puertos sin reloj); el ancestro manda si existe.
        sin_harness = mock.patch.object(puerto, "sesion_actual",
                                        return_value=None)
        sin_harness.start()
        self.addCleanup(sin_harness.stop)
        self.modulo = mock.Mock()
        self.llamados = []
        self.modulo.main.side_effect = lambda argv: self.llamados.append(argv) or 0

    def accion(self):
        error = io.StringIO()
        with mock.patch.object(os, "getcwd", return_value=str(self.repo)), \
             mock.patch.object(relay.skill_al_dia, "verificar", return_value=None), \
             mock.patch.object(importlib, "import_module", return_value=self.modulo), \
             contextlib.redirect_stderr(error):
            rc = relay.main(["inbox", "read", str(self.root)])
        return rc, error.getvalue()

    def avisos_al_po(self):
        return [m for m in inbox.messages(str(self.root), "PO")
                if m.text.startswith("[bloqueo]")]

    def test_cambio_de_hash_a_mitad_de_turno_avisa_al_po_y_bloquea_la_accion(self):
        archivo_sesiones.registrar(str(self.gestion), rol="pm",
                                   hash="hash_viejo", buzon="PM-x", sesion=_SES)
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES + '\n[roles.extra]\nbuzon = "PM-extra"\n', encoding="utf-8")
        relay.generar(self.repo)
        vigente = relay.hash_archivos(self.repo)

        rc, error = self.accion()

        self.assertEqual(rc, 1)
        self.assertEqual(self.llamados, [])
        self.assertIn("hash viejo", error)
        avisos = self.avisos_al_po()
        self.assertEqual(len(avisos), 1)
        for esperado in (_SES, "PM-x", "relay registrar", "--sesion", vigente):
            self.assertIn(esperado, avisos[0].text)

    def test_sesion_no_acreditada_sigue_rechazada_y_un_solo_aviso(self):
        archivo_sesiones.registrar(str(self.gestion), rol="pm", hash=self.hash,
                                   buzon="claude", sesion="ses_otra")

        rc1, error1 = self.accion()
        rc2, _ = self.accion()

        self.assertEqual((rc1, rc2), (1, 1))
        self.assertEqual(self.llamados, [])
        self.assertIn("sesión no registrada", error1)
        self.assertEqual(len(self.avisos_al_po()), 1)
        self.assertIsNone(next(
            (f for f in archivo_sesiones.registrados(str(self.gestion))
             if f.get("sesion") == _SES), None))

    def test_sin_buzon_en_el_entorno_el_aviso_nombra_el_de_la_fila(self):
        archivo_sesiones.registrar(str(self.gestion), rol="pm",
                                   hash="hash_viejo", buzon="PM-x", sesion=_SES)

        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": ""}):
            rc, _ = self.accion()

        self.assertEqual(rc, 1)
        avisos = self.avisos_al_po()
        self.assertEqual(len(avisos), 1)
        self.assertIn("PM-x", avisos[0].text)

    def test_hash_distinto_abre_un_aviso_nuevo(self):
        archivo_sesiones.registrar(str(self.gestion), rol="pm",
                                   hash="hash_viejo", buzon="PM-x", sesion=_SES)

        self.assertEqual(self.accion()[0], 1)
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES + '\n[roles.otro]\nbuzon = "PM-otro"\n', encoding="utf-8")
        relay.generar(self.repo)
        self.assertEqual(self.accion()[0], 1)

        avisos = self.avisos_al_po()
        self.assertEqual(len(avisos), 2)
        self.assertNotEqual(avisos[0].text, avisos[1].text)

    def test_rejection_names_registered_mailbox_or_says_so(self):
        archivo_sesiones.registrar(str(self.gestion), rol="pm",
                                   hash="hash_viejo", buzon="PM-x", sesion=_SES)
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES + '\n[roles.extra]\nbuzon = "PM-extra"\n', encoding="utf-8")
        relay.generar(self.repo)

        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": "PM-documentos"}):
            rc, _ = self.accion()
        self.assertEqual(rc, 1)
        avisos = self.avisos_al_po()
        self.assertEqual(len(avisos), 1)
        self.assertIn("PM-x", avisos[0].text)
        self.assertNotIn("PM-documentos", avisos[0].text)

        with mock.patch.dict(os.environ, {"AGENT_RELAY_SESION": "ses_sin_fila",
                                           "AGENT_RELAY_BUZON": "PM-documentos"}):
            rc, _ = self.accion()
        self.assertEqual(rc, 1)
        avisos = self.avisos_al_po()
        self.assertEqual(len(avisos), 2)
        self.assertIn("sin buzón registrado", avisos[1].text)
        self.assertNotIn("PM-documentos", avisos[1].text)


if __name__ == "__main__":
    unittest.main()
