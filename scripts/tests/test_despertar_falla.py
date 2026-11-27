"""DESPERTAR-FALLA: un buzón cuyo despertar no entrega es ATASCO, no «sin atasco».

2026-11-26: `.wakes.log` tenía 1048 «claude wake failed … sesion muerta» desde
el 23-11 y el buzón `claude` acumulaba 66 sin leer; `check` decía «sin atasco»
porque un wake fallido no cuenta como wake. Los PMs esperaban respuesta horas.

Candados:
1. Último wake fallido + no leído más viejo que dp_atasco_min: ATASCO con flag.
2. Último wake «skipped:» (sesión de app) cuenta igual.
3. Mismo fallo con el no leído reciente: no hay ATASCO (aún puede llegar por hook).
4. Último wake entregado: el fallo anterior no cuenta.
"""
import datetime
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import inbox  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 26, 20, 20, tzinfo=TZ)
FALLA = "2026-11-26 20:18 -0300 claude wake failed for s1: sesion muerta 's1'"
SALTA = "2026-11-26 20:18 -0300 claude skipped: s1 es sesion de app, cae a hook+check"
WOKE = "2026-11-26 20:19 -0300 claude woke s1 for M-2"


def linea(raw):
    p = raw.split()
    woke = len(p) >= 8 and p[4] == "woke" and p[6] == "for"
    return (raw, p[3], woke, p[7:] if woke else [])


def msg(enviado):
    return inbox.Message("M-1", "PM-a", enviado, "[bloqueo] espero respuesta", "unread")


class DespertarFallaTest(unittest.TestCase):
    def diag(self, crudas, enviado):
        with tempfile.TemporaryDirectory() as root:
            return inbox._diagnostico_buzon(root, "claude", [msg(enviado)],
                                            [linea(r) for r in crudas], "s1", HOY, [])

    def test_despertar_fallido_con_no_leido_viejo_es_atasco(self):
        texto, flag = self.diag([FALLA], "2026-11-26 16:39 -0300")
        self.assertIn("ATASCO (el despertar falla", texto)
        self.assertIn("claude: ATASCO el despertar falla", flag)

    def test_sesion_de_app_saltada_cuenta_como_fallo(self):
        _, flag = self.diag([SALTA], "2026-11-26 16:39 -0300")
        self.assertIsNotNone(flag)

    def test_no_leido_reciente_no_es_atasco(self):
        _, flag = self.diag([FALLA], "2026-11-26 20:19 -0300")
        self.assertIsNone(flag)

    def test_wake_entregado_despues_no_es_fallo(self):
        texto, _ = self.diag([FALLA, WOKE], "2026-11-26 16:39 -0300")
        self.assertNotIn("el despertar falla", texto)


if __name__ == "__main__":
    unittest.main()
