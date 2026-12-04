"""SESION-PROPIA-NO-HEREDADA (M-2934, bug 1): dos sesiones distintas bajo el
mismo entorno heredado del servicio NO comparten identidad.

T1 del ticket AVISOS-FALSOS-REGISTRO-Y-SKILL. Rojo sin el fix (el env
`AGENT_RELAY_SESION` mandaba antes de preguntar al puerto y el hijo heredaba
la sesión declarada): verde con él (manda el ancestro confirmado por
`harness.sesion_actual`; la sesión declarada nunca se hereda y sin identidad
propia el turno queda en None, fail-closed).
"""
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import harness as puerto  # noqa: E402
import core.session_archive as archivo_sesiones  # noqa: E402
import cli.relay as relay  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

_ROLES = ('[roles.po]\nbuzon = "PO"\n'
          '[roles.tecnica]\nbuzon = "claude"\n')
COMUN = "ses_servicio_comun_heredada"
VECINO = "PM-documentos"


class SesionPropiaNoHeredadaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.repo = base / "repo"
        self.gestion = base / "gestion"
        (self.repo / ".agent-relay").mkdir(parents=True, exist_ok=True)
        (self.gestion / "inbox").mkdir(parents=True)
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "gate de prueba"\n',
            encoding="utf-8")
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES, encoding="utf-8")
        relay.generar(self.repo)
        self.hash = relay.hash_archivos(self.repo)

    def _heredado(self):
        """El entorno envenenado que deja el servicio: sesión y buzón ajenos."""
        return mock.patch.dict(os.environ, {
            "AGENT_RELAY_SESION": COMUN,
            "AGENT_RELAY_BUZON": VECINO,
        }, clear=False)

    def test_el_ancestro_manda_sobre_el_env_heredado(self):
        with self._heredado(), \
                mock.patch.object(puerto, "sesion_actual",
                                  return_value=("opencode", "ses_propia")):
            self.assertEqual(relay.sesion_turno(), ("opencode", "ses_propia"))

    def test_env_explicito_vale_sin_ancestro(self):
        # Contrato del plugin (puertos sin reloj): sin ancestro que confirme,
        # la sesión declarada por llamada sigue valiendo.
        with self._heredado(), \
                mock.patch.object(puerto, "sesion_actual", return_value=None):
            self.assertEqual(relay.sesion_turno(), (None, COMUN))

    def test_sin_identidad_propia_fail_closed(self):
        with mock.patch.dict(os.environ, {}, clear=True), \
                mock.patch.object(puerto, "sesion_actual", return_value=None):
            self.assertIsNone(relay.sesion_turno())

    def _hash_registrado(self):
        # Sin el fix, el registro rechaza la sesión: es un rojo de aserción,
        # no un error de carga (registrar-pr exige rojo legítimo sin el fix).
        try:
            return relay.exigir_registro(str(self.repo))
        except relay.RechazoRegistro as rechazo:
            self.fail(f"registro rechazado: {rechazo}")

    def test_dos_sesiones_con_mismo_env_resuelven_su_propia(self):
        for ses, buzon in (("ses_a_dev", "PM-a"), ("ses_b_gate", "PM-b")):
            archivo_sesiones.registrar(str(self.gestion), rol="dev",
                                       hash=self.hash, buzon=buzon, sesion=ses)
        with self._heredado():
            with mock.patch.object(puerto, "sesion_actual",
                                   return_value=("opencode", "ses_a_dev")):
                self.assertEqual(self._hash_registrado(), self.hash)
            with mock.patch.object(puerto, "sesion_actual",
                                   return_value=("opencode", "ses_b_gate")):
                self.assertEqual(self._hash_registrado(), self.hash)

    def test_la_sesion_declarada_no_se_hereda_en_los_hijos(self):
        sucio = {"AGENT_RELAY_SESION": COMUN,
                 "AGENT_RELAY_BUZON": VECINO,
                 "PM_LINE": "3",
                 "OPENCODE_SESSION_ID": "ses_launcher",
                 "PATH": "/bin"}
        limpio = puerto.entorno_sin_sesiones(None, env=dict(sucio),
                                            dir_adapters="no-existe")
        self.assertNotIn("AGENT_RELAY_SESION", limpio)
        self.assertNotIn("AGENT_RELAY_BUZON", limpio)
        self.assertEqual(limpio["PATH"], "/bin")


if __name__ == "__main__":
    unittest.main()
