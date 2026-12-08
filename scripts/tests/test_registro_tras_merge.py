"""REGISTRO-TRAS-MERGE B/C/E: regenerar re-registra, el rechazo repara y el harness caído alarma.

Integración: binario real. En main fallan por aserción (la op no existe y
el rechazo posterior lo dice), nunca por excepción o import.
"""
import os
import tempfile
import unittest
from pathlib import Path

import core.session_archive as archivo_sesiones  # noqa: E402
try:
    from wakeup import wake as despertar_mod  # noqa: E402
except ImportError:  # en main no existe el cableado: el test falla por aserción, no por import
    despertar_mod = None
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import cli.relay as relay  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

_ROLES = ('[roles.po]\nbuzon = "PO"\n'
          '[roles.tecnica]\nbuzon = "claude"\n')
_SID = "ses_registro_tras_merge"


@integracion
@lento("binario relay real: generar/exigir y harness.alarma contra target/debug/relay")
class RegistroTrasMergeTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        self.repo, self.gestion = base / "repo", base / "gestion"
        self.root = self.gestion / "inbox"
        (self.repo / ".agent-relay").mkdir(parents=True, exist_ok=True)
        self.root.mkdir(parents=True)
        config_local(self.repo).write_text(
            f'gestion = "{self.gestion}"\ngate = "gate de prueba"\n', encoding="utf-8")
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(_ROLES, encoding="utf-8")
        relay.generar(self.repo)
        self.hash = relay.hash_archivos(self.repo)

    def acreditar(self, buzon, sid, harness="opencode"):
        with pm_sessions.locked(str(self.root)):
            registros = pm_sessions.registry(str(self.root))
            registros[buzon] = {"harness": harness, "id": sid}
            pm_sessions.save(str(self.root), registros)

    def exige(self, **kw):
        """Hash o literal de rechazo: el rojo es de aserción, no de error."""
        try:
            return relay.exigir_registro(self.repo, **kw)
        except ValueError as exc:
            return "RECHAZO: " + str(exc)

    def test_generar_repara_la_acreditada_y_la_ajena_sigue_fuera(self):
        self.acreditar("PM-x", _SID)
        archivo_sesiones.registrar(str(self.gestion), rol="pm", hash=self.hash, buzon="PM-x", sesion=_SID)
        archivo_sesiones.registrar(str(self.gestion), rol="pm", hash="v", buzon="PM-x", sesion="ses_ajena")
        (self.repo / ".agent-relay" / "proyecto.toml").write_text(_ROLES + '[roles.extra]\nbuzon = "X"\n', encoding="utf-8")
        self.assertTrue(relay.generar(self.repo), "la fuente nueva regenera")
        nuevo = relay.hash_archivos(self.repo)
        self.assertNotEqual(nuevo, self.hash)
        self.assertEqual(self.exige(sesion=_SID, buzon="PM-x"), nuevo)
        self.assertIn("RECHAZO", self.exige(sesion="ses_ajena", buzon="PM-x"))

    def test_rechazo_con_hash_viejo_repara_y_reintenta(self):
        self.acreditar("PM-x", _SID)
        archivo_sesiones.registrar(str(self.gestion), rol="pm", hash="hash_viejo", buzon="PM-x", sesion=_SID)
        self.assertEqual(self.exige(sesion=_SID, buzon="PM-x"), self.hash)

    def test_harness_caido_alarma_al_po_una_sola_vez(self):
        fn = getattr(despertar_mod, "_alarmar_harness", None)
        self.assertTrue(callable(fn), "wakeup.wake._alarmar_harness cablea harness.alarma")
        self.acreditar("PM-x", _SID)
        inbox.send(str(self.root), "PM-x", "PO", "[encargo] M-1 haz X")
        msgs = [m for m in inbox.messages(str(self.root), "PM-x") if m.unread]
        self.assertTrue(msgs, "hay un no leído que despierta")
        self.assertTrue(fn(str(self.root), "PM-x", "opencode", _SID, msgs), "la caída alarma")
        avisos = [f for f in ruteo._leer_hechos(str(self.root))
                  if f.get("clase") == "harness-caido"]
        self.assertEqual(len(avisos), 1, f"una sola alarma por caída: {avisos}")
        self.assertTrue(fn(str(self.root), "PM-x", "opencode", _SID, msgs), "ya avisado no repite")
        avisos = [f for f in ruteo._leer_hechos(str(self.root))
                  if f.get("clase") == "harness-caido"]
        self.assertEqual(len(avisos), 1, f"sigue una sola: {avisos}")


if __name__ == "__main__":
    unittest.main()
