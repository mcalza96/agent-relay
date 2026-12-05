"""WAKE-SIN-INUNDAR: el aviso de bloqueo es estado consultable, no mensaje.

Cinco casos del ticket, sin procesos reales y con buzón temporal como
`test_bloqueos.py`. El sexto candado reproduce el `KeyError
'_lanzar_nucleo_por_ruta'` que disparó la inundación del 29-11 cuando
`scripts/lanzar.py` pasó a ser un puente.

(RUST-32 R4: `state_notices` se retiró; el bloqueo se anota por
`ruteo.enviar(clase="estado")` —solo fila JSONL de constancia— y la marca
antiduplicado vive en `.wake-bloqueos.log`. Los casos de `activos`/apagado
de clave se documentan en §R4.)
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
        return [ln for ln in self.log_lineas() if ln.startswith(f"{pm} ")]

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
    def test_01_cincuenta_vueltas_sin_duplicar_cero_filas_en_buzon(self):
        msgs = self.mensajes(n=3)
        for _ in range(50):
            wake_nucleo._notify_po_bloqueo(self.root, self.pm, msgs, "sin sesion")
            wake_nucleo._stale_bloqueos(self.root, self.pm, msgs)
        self.assertEqual(self.filas_buzon(), [])
        self.assertEqual(len(self.claves()), 3)
        self.assertEqual(len(self.log_lineas()), 3)

    # 2
    def test_02_falla_tras_escribir_no_duplica_en_las_siguientes_vueltas(self):
        msgs = self.mensajes(n=3)

        def falla(_root, _clase, _remitente, _texto, **_kw):
            raise KeyError("_lanzar_nucleo_por_ruta")  # la falla real del 29-11

        # La marca del log se escribe ANTES de anotar: una falla posterior no
        # repite la marca en las siguientes vueltas.
        with mock.patch.object(ruteo, "enviar", side_effect=falla):
            for _ in range(20):
                wake_nucleo._notify_po_bloqueo(self.root, self.pm, msgs, "sin sesion")
        self.assertEqual(self.filas_buzon(), [])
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
        # La fila vieja de wake sigue intacta y no se crea ninguna nueva.
        self.assertEqual(self.filas_buzon(), [m for m in todos if m.sender == "wake"])
        # La marca solo nombra el sin-leer real, nunca el id de wake.
        self.assertEqual(self.claves(), [f"{self.pm} {msgs[0].id}"])
        self.assertNotIn(wake_id, self.claves()[0])

    # 4
    def test_04_leido_no_reavisa_y_no_emite_al_dueno(self):
        msgs = self.mensajes(n=2)
        wake_nucleo._notify_po_bloqueo(self.root, self.pm, msgs, "sin sesion")
        self.assertEqual(len(self.log_lineas()), 2)
        inbox.ack(self.root, self.pm, [m.id for m in msgs])
        wake_nucleo._notify_po_bloqueo(
            self.root, self.pm, inbox.messages(self.root, self.pm), "sin sesion")
        # Leído: silencio — ni marca nueva ni aviso al dueño.
        self.assertEqual(len(self.log_lineas()), 2)
        avisos = [m for m in inbox.messages(self.root, roles.po(self.root))
                  if "[al-dueño]" in (m.text or "")]
        self.assertEqual(avisos, [])

    # (RUST-32 R4: el caso 5 —dos textos unidos en una clave de estado— se
    # retiró con `state_notices`; `clase="estado"` hoy es solo constancia
    # JSONL sin agrupado por objeto. Ver §R4.)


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
