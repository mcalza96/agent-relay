"""R2 M-432: un solo nucleo de wake contra el puerto.

`despertar.despertar` corre el bucle de `despertar_nucleo` contra
`Harness.encontrar/estado/enviar` (sin subprocesos, sin drivers): misma
politica que los drivers con el puerto en dobles. Sin procesos reales.
"""
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import wakeup.wake as despertar  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402


class Falso:
    """Doble del puerto con guiones configurables (memoria, sin procesos)."""

    def __init__(self, sid="sid-1", ocupada=False, enviar=True, encontrar=None):
        self.sid = sid
        self.ocupada = ocupada
        self.retorno_enviar = enviar
        self.forzar_encontrar = encontrar
        self.enviados = []
        self.vistos_estado = []

    def encontrar(self, root, buzon):
        if isinstance(self.forzar_encontrar, Exception):
            raise self.forzar_encontrar
        return self.forzar_encontrar if self.forzar_encontrar is not None else self.sid

    def estado(self, sid):
        self.vistos_estado.append(sid)
        if isinstance(self.ocupada, Exception):
            raise self.ocupada
        if callable(self.ocupada):
            libre = self.ocupada(sid)
        else:
            libre = self.ocupada
        return {"estado": "ocupada" if libre else "inactiva", "desde": ""}

    def enviar(self, sid, texto):
        self.enviados.append((sid, texto))
        if isinstance(self.retorno_enviar, Exception):
            raise self.retorno_enviar
        return self.retorno_enviar


class DespertarPuertoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        self.falso = Falso()
        self.creados = []

    def crear(self, harness, root):
        self.creados.append(harness)
        return self.falso

    def registra(self, buzon, harness, sid):
        with pm_sessions.locked(self.root):
            records = pm_sessions.registry(self.root)
            records[buzon] = {"harness": harness, "id": sid}
            pm_sessions.save(self.root, records)
        self.falso.sid = sid  # el puerto vigente coincide con el registro

    def despierta(self, buzon, **kw):
        return despertar.despertar(self.root, buzon, crear=self.crear, **kw)

    def log(self):
        try:
            with open(os.path.join(self.root, ".wakes.log"), encoding="utf-8") as f:
                return f.read()
        except FileNotFoundError:
            return ""

    def test_sin_no_leidos_no_despierta(self):
        self.registra("PM-c", "codex", "hilo-1")
        rc, linea = self.despierta("PM-c")
        self.assertEqual((rc, linea), (0, "nothing new unread"))
        self.assertEqual(self.falso.enviados, [])

    def test_sin_puerto_cae_a_hook_check_y_deja_linea(self):
        self.registra("PM-f", "fabuloso", "sid-1")
        rc, linea = despertar.despertar(self.root, "PM-f")
        self.assertEqual(rc, 0)
        self.assertIn("sin puerto para fabuloso", linea)
        self.assertIn("sin puerto para fabuloso", self.log())

    def test_enviar_que_falla_deja_linea_y_no_despierta(self):
        self.registra("PM-a", "opencode", "ses-1")
        self.falso.retorno_enviar = RuntimeError("cola caida")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-1 haz X")
        rc, linea = self.despierta("PM-a")
        self.assertEqual(rc, 0)
        self.assertEqual(linea, "wake not sent; mail remains unread")
        self.assertIn("wake failed for ses-1", self.log())

    def test_otro_despertador_gana(self):
        self.registra("PM-a", "opencode", "ses-1")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-1 haz X")
        import wakeup.wake_core as nucleo
        with nucleo.candado_buzon(self.root, "PM-a"):
            rc, linea = self.despierta("PM-a")
        self.assertEqual((rc, linea), (0, "another waker is on it"))
        self.assertEqual(self.falso.enviados, [])

    def test_puerto_roto_no_rompe_el_watcher(self):
        self.registra("PM-a", "opencode", "ses-1")
        self.falso.forzar_encontrar = RuntimeError("base caida")
        inbox.send(self.root, "PM-a", "PO", "[encargo] M-1 haz X")
        rc, linea = self.despierta("PM-a")
        self.assertEqual(rc, 0)
        self.assertIn("hook+check", linea)
        self.assertEqual(self.falso.enviados, [])



if __name__ == "__main__":
    unittest.main()
