"""REGISTRO-RECHAZO-REPARA (wake): re-registra al despertar solo si el PM acredita la sesión.

Dobles: puerto en memoria y gestión/repo temporales, sin git ni subprocesos.
Cada test falla en main con una aserción sobre el registro resultante.
"""
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import core.session_archive as archivo_sesiones  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import cli.relay as relay  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

_ROLES = ('[roles.po]\nbuzon = "PO"\n'
          '[roles.tecnica]\nbuzon = "claude"\n')
_SID = "ses_wake_reregistra"


class FalsoPuerto:
    """Doble del puerto: encontrar/estado/enviar, sin base ni proceso."""

    def __init__(self, sid):
        self.sid = sid
        self.enviados = []

    def encontrar(self, root, buzon):
        return self.sid

    def estado(self, sid):
        return {"estado": "inactiva", "despertable": True}

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        return True


class WakeReregistraTest(unittest.TestCase):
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
        self.falso = FalsoPuerto(_SID)

    def acreditar(self, buzon, sid, harness="opencode"):
        with pm_sessions.locked(str(self.root)):
            registros = pm_sessions.registry(str(self.root))
            registros[buzon] = {"harness": harness, "id": sid}
            pm_sessions.save(str(self.root), registros)

    def fila(self, sesion, hash_, buzon="PM-x", rol="pm"):
        archivo_sesiones.registrar(str(self.gestion), rol=rol, hash=hash_,
                                   buzon=buzon, sesion=sesion)

    def despierta(self, buzon="PM-x"):
        return despertar.despertar(str(self.root), buzon,
                                   crear=lambda *_: self.falso)

    def test_sesion_acreditada_con_hash_viejo_se_reregistra_y_el_ack_pasa(self):
        self.acreditar("PM-x", _SID)
        self.fila(_SID, "hash_viejo")
        self.fila("ses_desconocida", "hash_viejo")
        # RUST-54 R3: no unread message. The repair runs before the round, so
        # the wake stops at "nothing new unread" and never reaches the engine.
        rc, linea = self.despierta()

        self.assertEqual((rc, linea), (0, "nothing new unread"))
        filas = archivo_sesiones.registrados(str(self.gestion))
        self.assertEqual([f["hash"] for f in filas if f.get("sesion") == _SID],
                         [self.hash])
        # La sesión ajena no se registra sola: su fila queda como estaba.
        self.assertTrue(any(f.get("sesion") == "ses_desconocida"
                            and f["hash"] == "hash_viejo" for f in filas))
        self.assertEqual(relay.exigir_registro(str(self.repo), sesion=_SID,
                                               buzon="PM-x"), self.hash)
        # Ya vigente: un segundo despertar no reescribe la fila.
        with mock.patch.object(archivo_sesiones, "registrar") as registrar:
            self.despierta()
        registrar.assert_not_called()


if __name__ == "__main__":
    unittest.main()
