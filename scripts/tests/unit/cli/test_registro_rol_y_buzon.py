"""REGISTRO-ROL-Y-BUZON: rol sin capitalización, dev sin buzón heredado y filas muertas sin efecto.

Tests unitarios: gestión y repo temporales por parámetro, sin git ni subprocesos.
"""
import contextlib
import io
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import core.session_archive as archivo_sesiones  # noqa: E402
import harness as puerto  # noqa: E402 -- el escenario es sin ancestro: la identidad la da el env
import cli.relay as relay  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

_ROLES = ('[roles.po]\nbuzon = "PO"\n'
          '[roles.tecnica]\nbuzon = "claude"\n')
_SESION = "ses_registro_rol_y_buzon"
_MUERTA = "ses_registro_muerta"


class RegistroRolYBuzonTest(unittest.TestCase):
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

    def registrar(self, rol):
        salida, error = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(salida), contextlib.redirect_stderr(error):
            rc = relay.main(["registrar", "--rol", rol, str(self.repo)])
        return rc, salida.getvalue(), error.getvalue()

    def fila(self, *, rol, hash_, buzon, sesion):
        archivo_sesiones.registrar(self.gestion, rol=rol, hash=hash_,
                                   buzon=buzon, sesion=sesion)

    def archivar(self, sesion):
        mes = self.gestion / archivo_sesiones.DIR / "2026-12"
        mes.mkdir(parents=True, exist_ok=True)
        (mes / (sesion + ".jsonl.gz")).write_bytes(b"")

    def exige(self, **kwargs):
        """Resultado o literal de rechazo: el rojo es de aserción, no de error."""
        try:
            return relay.exigir_registro(self.repo, **kwargs)
        except ValueError as exc:
            return str(exc)

    def test_re_registrar_po_reemplaza_la_fila_PO_y_levanta_el_rechazo(self):
        self.fila(rol="PO", hash_="hash_viejo", buzon="claude", sesion=_SESION)
        self.assertIn("hash viejo", str(self.exige(sesion=_SESION, buzon="claude")))
        rc, salida, error = self.registrar("po")
        self.assertEqual((rc, error), (0, ""))
        self.assertIn("registrado con hash " + self.hash, salida)
        filas = archivo_sesiones.registrados(self.gestion)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["rol"], "po")
        self.assertEqual(filas[0]["hash"], self.hash)
        self.assertEqual(filas[0]["buzon"], "claude")
        self.assertEqual(self.exige(sesion=_SESION, buzon="claude"), self.hash)

    def test_dev_no_hereda_el_buzon_del_proceso_que_lo_lanzo(self):
        rc, _, error = self.registrar("dev")
        self.assertEqual((rc, error), (0, ""))
        filas = archivo_sesiones.registrados(self.gestion)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["rol"], "dev")
        self.assertEqual(filas[0]["sesion"], _SESION)
        self.assertIsNone(filas[0]["buzon"])

    def test_sesion_muerta_con_hash_vigente_no_autoriza_por_si_sola(self):
        self.fila(rol="po", hash_=self.hash, buzon="claude", sesion=_MUERTA)
        self.fila(rol="po", hash_=self.hash, buzon="claude", sesion=_SESION)
        self.archivar(_MUERTA)
        self.assertTrue(str(self.exige(sesion=_MUERTA)).startswith("sesión no registrada"))

    def test_sin_sesion_no_adopta_filas_de_otras_sesiones(self):
        self.fila(rol="po", hash_="hash_viejo", buzon="claude", sesion=_MUERTA)
        with mock.patch.dict(os.environ, {"AGENT_RELAY_SESION": ""}):
            error = self.exige(buzon="claude")
        self.assertIn("no session detected (declare AGENT_RELAY_SESION)", error)
        self.assertNotIn("hash viejo", error)

    def test_dev_con_buzon_del_po_se_rechaza(self):
        self.fila(rol="po", hash_=self.hash, buzon="claude", sesion=_SESION)
        with self.assertRaisesRegex(ValueError, "PO mailbox"):
            archivo_sesiones.registrar(self.gestion, rol="dev-x", hash=self.hash,
                                       buzon="claude", sesion="ses_dev_nueva")

if __name__ == "__main__":
    unittest.main()
