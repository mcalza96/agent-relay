"""WAKE-SIN-INUNDAR: el aviso de bloqueo es estado consultable, no mensaje.

Cinco casos del ticket, sin procesos reales y con buzón temporal como
`test_bloqueos.py`. El sexto candado reproduce el `KeyError
'_lanzar_nucleo_por_ruta'` que disparó la inundación del 29-11 cuando
`scripts/lanzar.py` pasó a ser un puente.
"""
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
sys.path.insert(0, str(SCRIPTS))

import core.paths  # noqa: E402
import messaging.state_notices as estado_avisos  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import core.roles as roles  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402

T0 = 1_800_000_000.0


class WakeSinInundarTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name
        managed = mock.patch.object(wake_nucleo.pm_sessions, "managed",
                                    return_value=True)
        managed.start()
        self.addCleanup(managed.stop)
        self.pm = "PM-urgencias"

    def mensajes(self, texto="[aviso] tarea", sender="PM-x", n=3):
        for _ in range(n):
            inbox.send(self.root, self.pm, sender, texto)
        return inbox.messages(self.root, self.pm)

    def claves(self, pm=None):
        pm = pm or self.pm
        clave = f"wake:bloqueo:{pm}"
        return [f for f in estado_avisos.filas(self.root) if f.get("clave") == clave]

    def log_lineas(self):
        ruta = os.path.join(self.root, wake_nucleo.BLOQUEO_LOG)
        try:
            return Path(ruta).read_text(encoding="utf-8").splitlines()
        except FileNotFoundError:
            return []

    def filas_buzon(self, prefijo="[bloqueo]"):
        return [m for m in inbox.messages(self.root, self.pm)
                if (m.text or "").startswith(prefijo)]

    # 1
    def test_01_cincuenta_vueltas_una_clave_cero_filas_en_buzon(self):
        msgs = self.mensajes(n=3)
        for _ in range(50):
            wake_nucleo._notify_po_bloqueo(self.root, self.pm, msgs, "sin sesion")
            wake_nucleo._stale_bloqueos(self.root, self.pm, msgs)
        self.assertEqual(self.filas_buzon(), [])
        self.assertEqual(len(self.claves()), 1)
        self.assertEqual(len(estado_avisos.filas(self.root)), 1)
        self.assertEqual(len(self.log_lineas()), 3)

    # 2
    def test_02_falla_tras_escribir_no_duplica_en_las_siguientes_vueltas(self):
        msgs = self.mensajes(n=3)
        original = inbox.send

        def escribe_y_falla(root, to, sender, texto, *a, **kw):
            original(root, to, sender, texto, *a, **kw)
            raise KeyError("_lanzar_nucleo_por_ruta")  # la falla real del 29-11

        with mock.patch.object(inbox, "send", side_effect=escribe_y_falla):
            for _ in range(20):
                wake_nucleo._notify_po_bloqueo(self.root, self.pm, msgs, "sin sesion")
        self.assertEqual(self.filas_buzon(), [])
        self.assertEqual(len(estado_avisos.filas(self.root)), 1)
        self.assertEqual(len(self.log_lineas()), 3)

    # 3
    def test_03_mensaje_de_wake_nunca_es_objeto_del_aviso(self):
        msgs = self.mensajes(texto="[aviso] tarea real", n=1)
        inbox.send(self.root, self.pm, "wake",
                   f"[bloqueo] {self.pm} {msgs[0].id} sin sesion (2026-11-29 05:52 -0300)",
                   clase="tecnico")  # fila vieja de antes del fix
        todos = inbox.messages(self.root, self.pm)
        wake_id = todos[-1].id
        wake_nucleo._notify_po_bloqueo(self.root, self.pm, todos, "sin sesion")
        wake_nucleo._stale_bloqueos(self.root, self.pm, todos)
        self.assertEqual(len(self.claves()), 1)
        texto = self.claves()[0]["texto"]
        self.assertIn("M-1", texto)
        self.assertIn("1 sin leer", texto)
        self.assertNotIn(wake_id, texto)

    # 4
    def test_04_leido_apaga_la_clave_y_no_emite_al_dueno(self):
        msgs = self.mensajes(n=2)
        anotar = estado_avisos.anotar
        con_reloj = mock.patch.object(
            estado_avisos, "anotar",
            side_effect=lambda root, remitente, texto, **kw: anotar(
                root, remitente, texto, ahora=T0, **kw))
        with con_reloj:
            wake_nucleo._notify_po_bloqueo(self.root, self.pm, msgs, "sin sesion")
            inbox.ack(self.root, self.pm, [m.id for m in msgs])
            wake_nucleo._notify_po_bloqueo(
                self.root, self.pm, inbox.messages(self.root, self.pm), "sin sesion")
        self.assertEqual(len(estado_avisos.filas(self.root)), 1)
        fin = T0 + estado_avisos.ventana_s() + 1
        self.assertEqual(estado_avisos.activos(self.root, ahora=fin), [])
        self.assertEqual(estado_avisos.revisar_alarma(self.root, ahora=fin), [])
        avisos = [m for m in inbox.messages(self.root, roles.po(self.root))
                  if "[al-dueño]" in (m.text or "")]
        self.assertEqual(avisos, [])

    # 5
    def test_05_objeto_declarado_une_dos_textos_en_una_clave(self):
        ruteo.enviar(self.root, "estado", "wake", "[aviso] sin leer >10min",
                     objeto="x")
        ruteo.enviar(self.root, "estado", "wake", "[aviso] sin sesion",
                     objeto="x")
        filas = estado_avisos.filas(self.root)
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]["clave"], "wake:x")
        self.assertIn("sin sesion", filas[0]["texto"])


class LanzarPorRutaConPuenteTest(unittest.TestCase):
    """El KeyError del 29-11: cargar el puente `lanzar.py` bajo un nombre
    ausente de `core.layout.MODULES` (`alias(__name__)` → `MODULES[viejo]`)."""

    def test_06_puente_no_rompe_el_resolutor_por_ruta(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        (base / "scripts" / "dw").mkdir(parents=True)
        (base / "scripts" / "launcher").mkdir(parents=True)
        (base / "scripts" / "lanzar.py").write_text(
            "from core.bridge import alias; alias(__name__)\n", encoding="utf-8")
        (base / "scripts" / "launcher" / "launch.py").write_text(
            "import sys\nMARCA = 'destino-movido'\n"
            "sys.modules['lanzar'] = sys.modules[__name__]\n", encoding="utf-8")
        previos = {n: sys.modules.get(n) for n in ("lanzar", dw_nucleo._LANZAR_NOMBRE)}
        self.addCleanup(self._restaura, previos)
        with mock.patch.object(core.paths, "SCRIPTS", base / "scripts"), \
                mock.patch.object(core.paths, "REPO", base), \
                mock.patch.object(dw_nucleo, "__file__", str(base / "scripts/worktree/state.py")):
            modulo = dw_nucleo.lanzar_modulo()
        self.assertEqual(getattr(modulo, "MARCA", None), "destino-movido")
        self.assertIs(sys.modules[dw_nucleo._LANZAR_NOMBRE], modulo)

    @staticmethod
    def _restaura(previos):
        for nombre, modulo in previos.items():
            if modulo is None:
                sys.modules.pop(nombre, None)
            else:
                sys.modules[nombre] = modulo


if __name__ == "__main__":
    unittest.main()
