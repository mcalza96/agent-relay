"""SESION-NACE-MUERTA: wait 499 sin mensajes ni actividad se observa terminada.

El puerto entrega la observación (wait, mensajes, última actividad); el núcleo
decide «terminada o idle». `descartar` pasa por `_idle` (worktree/close.py).
"""
import datetime
import os
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import harness  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402

SID = "ses_dd3617129"
PID = "OT-MECANICAS-SIMPLE-01--PM-operativo--20261130102020-34861"
TICKET = "OT-MECANICAS-SIMPLE-01"
AHORA = datetime.datetime(2026, 11, 30, 10, 40, tzinfo=datetime.timezone.utc)


def _hace(segundos):
    return (AHORA - datetime.timedelta(seconds=segundos)).isoformat()


class _Puerto:
    """Solo observación del harness: sin política de vida ni mensajes propios."""

    CAPACIDADES = frozenset({harness.LANZAR})

    def __init__(self, wait=499, mensajes=0, actividad=1200):
        self.visto = {"estado": "ocupada", "desde": _hace(actividad),
                      "wait": wait, "mensajes": mensajes}

    def estado(self, sid):
        if sid != SID:
            raise KeyError(sid)
        return dict(self.visto)

    def activas(self, root, entries):
        # El harness sigue contando el pedido como activo: la muerte al nacer la
        # decide el punto único (`worktree.state_store`), no la ausencia en esta lista.
        return list(entries)


class SesionNaceMuertaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        self.entry = {"id": PID, "ticket": TICKET, "session": SID,
                      "harness": "ficticio", "project": os.path.join(self.tmp.name, "app")}

    def _con_puerto(self, puerto):
        modulo = SimpleNamespace(CAPACIDADES=puerto.CAPACIDADES,
                                 crear=lambda root: puerto)
        parche = patch.object(harness, "cargar", return_value=modulo)
        parche.start()
        self.addCleanup(parche.stop)

    def _abierto(self):
        # Sin parchear el motor: `pedido_abierto` pasa por el `estado()` real.
        return inbox.pedido_abierto(self.root, TICKET, retry=True,
                                    registros=[self.entry])

    def test_wait_499_sin_mensajes_la_da_por_terminada_y_descarta(self):
        self._con_puerto(_Puerto())
        try:
            idle = dw_nucleo._idle(self.root, self.entry, "")
        except ValueError as exc:
            self.fail(f"sesión muerta al nacer no observada como terminada/idle: {exc}")
        self.assertIsNone(idle)
        self.assertIsNone(self._abierto())
        self.assertEqual(wake_nucleo.estado_pedido(self.entry, self.root), "terminal")

    def test_sesion_viva_con_mensajes_recientes_sigue_bloqueando(self):
        self._con_puerto(_Puerto(wait=0, mensajes=3, actividad=2))
        with self.assertRaisesRegex(ValueError, "terminada/idle"):
            dw_nucleo._idle(self.root, self.entry, "")
        self.assertEqual(self._abierto(), PID)
        # El puerto incompleto cuenta como «desconocido» (fail-closed): también
        # bloquea; lo que no puede es volverse «terminal» y liberar el cupo.
        self.assertNotEqual(wake_nucleo.estado_pedido(self.entry, self.root), "terminal")


if __name__ == "__main__":
    unittest.main()
