"""BLOQUEO-AL-DECISOR: el [bloqueo] de M-120 llega al que decide en la misma pasada.

Pasadas sobre buzones reales en un `TemporaryDirectory`: sin sleep, sin
subprocess y sin red. Sobre la base sin el fix los dos tests fallan por aserción
(no por error de import ni excepción). Semilla del ticket Rust equivalente:
reproducir la copia con dobles en el núcleo Rust, sin red ni proceso real.
"""
import contextlib
import io
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import tests  # noqa: F401 — aísla reloj, gestión y procesos del suite

import messaging.mailbox as inbox
from config_fixture import config_local, config_proyecto

DEV = "dev-RUST-21B-UN-ESCRITOR-PY"
PM = "PM-rust"
DECISOR = "claude"
M120 = ("[bloqueo] RUST-21B R3: opcion (a) no pasa el gate. Reverti `_tick_skip` "
        "a `os.makedirs`+`open`: `test_un_escritor` falla con las 2 escrituras "
        "en `launcher/launch.py:801,803`. Los dos candados son mutuamente "
        "excluyentes. Necesito candados-ok para agregar `abrir_estado`/"
        "`crear_dir_estado` a ESCRITURA en `test_pulso_conteos.py`, con test "
        "que siga fallando y medicion oculta (regla 4). ¿Autorizas?")
SIN_PEDIDO = ("[bloqueo] RUST-21B R3: el gate salio rojo por un test viejo "
              "de la base; arbol limpio, sin entregar. ¿Como sigo?")


class BloqueoAlDecisorTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="bloqueo-decisor-")
        self.addCleanup(tmp.cleanup)
        self.proyecto = Path(tmp.name) / "app"
        (self.proyecto / ".agent-relay").mkdir(parents=True)
        self.root = self.proyecto / "inbox"
        self.root.mkdir()
        config_local(self.proyecto).write_text(
            f'gestion = "{self.proyecto}"\nasistente_dueno = "asistente"\n',
            encoding="utf-8")
        config_proyecto(self.proyecto).write_text(
            '[roles.po]\nbuzon = "PO"\n'
            '[roles.tecnica]\nbuzon = "claude"\n'
            'acciones = ["autoriza:candados-ok"]\n',
            encoding="utf-8")
        suelto = mock.patch("core.projects.suelto", return_value=None)
        suelto.start()
        self.addCleanup(suelto.stop)

    def enviar(self, texto):
        err = io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            codigo = inbox.main(["send", str(self.root), "--to", PM,
                                 "--from", DEV, texto])
        self.assertEqual(err.getvalue(), "")
        return codigo

    def filas(self, buzon):
        return inbox.messages(str(self.root), buzon)

    def test_01_candados_ok_llega_al_decisor_y_al_pm(self):
        self.assertEqual(self.enviar(M120), 0)
        pm = self.filas(PM)
        self.assertEqual(len(pm), 1)
        self.assertTrue(pm[0].text.startswith("[bloqueo]"))
        decisor = self.filas(DECISOR)
        self.assertEqual(len(decisor), 1)  # rojo en la base: nadie copió M-120
        self.assertTrue(decisor[0].text.startswith("[bloqueo]"))
        self.assertIn("candados-ok", decisor[0].text)
        self.assertIn("abrir_estado", decisor[0].text)
        # Misma clave: reenviar el mismo hecho no duplica la copia.
        self.assertEqual(self.enviar(M120), 0)
        self.assertEqual(len(self.filas(PM)), 2)
        self.assertEqual(len(self.filas(DECISOR)), 1)

    def test_02_sin_pedido_no_se_copia(self):
        self.assertEqual(self.enviar(M120), 0)
        self.assertEqual(len(self.filas(DECISOR)), 1)  # rojo en la base también
        self.assertEqual(self.enviar(SIN_PEDIDO), 0)
        self.assertEqual(len(self.filas(PM)), 2)
        self.assertEqual(len(self.filas(DECISOR)), 1)
        self.assertNotIn("sin entregar", self.filas(DECISOR)[0].text)


if __name__ == "__main__":
    unittest.main()
