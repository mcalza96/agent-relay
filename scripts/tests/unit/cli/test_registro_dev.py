"""REGISTRO-DEV (M-6319): el guard rechaza al dev vivo y le sugiere registrarse como PM.

Semilla del ticket Rust equivalente (regla M-2792): `reparo_registro.rs` /
`registro.reparar` debe reparar también la fila del dev sin rol acreditada
por recibo de `lanzar`, y el aviso nunca debe sugerir `--rol pm` a un dev.

Tests unitarios: gestión y repo temporales, dobles, sin red ni binario.
Los tres fallan en la base por aserción, no por import.
"""
import json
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
_SES = "ses_registro_dev"


class RegistroDevTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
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
            "AGENT_RELAY_BUZON": "dev",
            "AGENT_RELAY_SESION": _SES,
        }, clear=False)
        entorno.start()
        self.addCleanup(entorno.stop)
        sin_harness = mock.patch.object(puerto, "sesion_actual",
                                        return_value=None)
        sin_harness.start()
        self.addCleanup(sin_harness.stop)

    def fila_legada(self, fila):
        """Fila tal cual la dejó el registro viejo: puede no traer `rol`."""
        ruta = Path(archivo_sesiones.ruta_registro(str(self.gestion)))
        ruta.parent.mkdir(parents=True, exist_ok=True)
        with open(ruta, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")

    def recibo_lanzar(self, sesion):
        qdir = self.root / ".lanzar"
        qdir.mkdir(parents=True, exist_ok=True)
        with open(qdir / "log", "a", encoding="utf-8") as fh:
            fh.write(json.dumps({"id": "REGISTRO-DEV--x", "session": sesion,
                                 "harness": "opencode", "buzon": "dev",
                                 "rol": "dev"}) + "\n")

    def avisos_al_po(self):
        return [m for m in inbox.messages(str(self.root), "PO")
                if m.text.startswith("[bloqueo]")]

    def avisar(self, sesion):
        try:
            relay.exigir_registro(self.repo, sesion=sesion, buzon="dev")
            return None
        except relay.RechazoRegistro as rechazo:
            self.assertTrue(relay.aviso_rechazo_registro(rechazo))
            return self.avisos_al_po()[-1].text

    def test_aviso_buzon_dev_sin_rol_sugiere_dev_nunca_pm(self):
        # M-6319: la fila del dev no trae `rol`; el aviso sugería `--rol pm`.
        self.fila_legada({"sesion": _SES, "hash": "hash_viejo",
                          "buzon": "dev", "harness": "opencode"})
        texto = self.avisar(_SES)
        self.assertIn("--rol dev", texto)
        self.assertNotIn("--rol pm", texto)

    def test_aviso_sin_rol_conocido_no_sugiere_comando(self):
        # Fail-closed: sin rol ni buzón conocido, el aviso no inventa comando.
        self.fila_legada({"sesion": "ses_otra", "hash": self.hash,
                          "buzon": "PM-x", "harness": "opencode",
                          "rol": "pm"})
        with mock.patch.dict(os.environ, {"AGENT_RELAY_BUZON": ""}):
            texto = self.avisar("ses_sin_fila")
        self.assertIn("sin buzón registrado", texto)
        self.assertNotIn("relay registrar", texto)

    def test_dev_vivo_de_lanzar_sobrevive_a_la_regeneracion(self):
        # Punto 2 del ticket: `lanzar` registra al dev con el hash del worktree;
        # si `.agent-relay/` se regenera después, el dev vivo sigue autorizado.
        # Medido en M-6319: la fila trae hash viejo (no sin hash) y NO trae rol,
        # por eso ni el binario la repara (`reparar_una` no devuelve filas sin rol).
        self.recibo_lanzar(_SES)
        self.fila_legada({"sesion": _SES, "hash": self.hash,
                          "buzon": "dev", "harness": "opencode"})
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES + '[roles.extra]\nbuzon = "X"\n', encoding="utf-8")
        self.assertTrue(relay.generar(self.repo))
        nuevo = relay.hash_archivos(self.repo)
        self.assertNotEqual(nuevo, self.hash)
        with mock.patch.object(relay, "_muerta", return_value=False):
            try:
                resultado = relay.exigir_registro(self.repo, sesion=_SES,
                                                 buzon="dev")
            except ValueError as exc:
                self.fail("dev vivo rechazado tras regenerar: %s" % exc)
        self.assertEqual(resultado, nuevo)
        filas = [f for f in archivo_sesiones.registrados(str(self.gestion))
                 if f.get("sesion") == _SES]
        self.assertEqual(len(filas), 1, "la fila legada se reemplaza, no se duplica")
        self.assertEqual(filas[0]["hash"], nuevo)
        self.assertEqual(filas[0].get("buzon"), "dev")

    def test_dev_con_rol_se_repara_sin_duplicar(self):
        self.recibo_lanzar(_SES)
        archivo_sesiones.registrar(str(self.gestion), rol="dev-x",
                                   hash=self.hash, buzon=None,
                                   harness="opencode", sesion=_SES)
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(
            _ROLES + '[roles.extra]\nbuzon = "X"\n', encoding="utf-8")
        self.assertTrue(relay.generar(self.repo))
        nuevo = relay.hash_archivos(self.repo)
        with mock.patch.object(relay, "_muerta", return_value=False):
            try:
                resultado = relay.exigir_registro(self.repo, sesion=_SES,
                                                 buzon="dev")
            except ValueError as exc:
                self.fail("dev vivo rechazado tras regenerar: %s" % exc)
        self.assertEqual(resultado, nuevo)
        filas = [f for f in archivo_sesiones.registrados(str(self.gestion))
                 if f.get("sesion") == _SES]
        self.assertEqual([(f.get("rol"), f.get("hash")) for f in filas],
                         [("dev-x", nuevo)])


if __name__ == "__main__":
    unittest.main()
