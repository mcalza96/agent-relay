"""SEND-DESTINO-VALIDO: `send` no crea buzones fantasmas (PO-costos, dev-ihuérfanos).

El alias de un rol, un PM sin sesión y un dev sin pedido vivo se rechazan antes
de escribir; PO, un PM registrado y un dev con pedido vivo siguen escribiendo.
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
import inbox  # noqa: E402


class SendDestinoValidoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = os.path.join(self.tmp.name, "inbox")
        os.makedirs(self.root)
        fondo = mock.patch.object(inbox.proyectos, "suelto")
        fondo.start()
        self.addCleanup(fondo.stop)

    def registrar(self, datos):
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump(datos, f)

    def cli(self, to):
        # UN-MENSAJE-POR-HECHO: al buzón con rol po, un PM pide con [encargo].
        texto = "[encargo] hola" if to == "PO" else "[aviso] hola"
        err = io.StringIO()
        with contextlib.redirect_stderr(err), contextlib.redirect_stdout(io.StringIO()):
            code = inbox.main(["send", self.root, "--to", to, "--from", "PM-x", texto])
        return code, err.getvalue()

    def test_alias_po_rechaza_y_sugiere_PO_sin_crear_archivo(self):
        self.registrar({"PM-urgencias": {"id": "ses-pm"}})
        code, err = self.cli("PO-costos")
        self.assertNotEqual(code, 0)
        self.assertIn("PO", err)
        self.assertFalse(os.path.exists(os.path.join(self.root, "PO-costos.md")))

    def test_alias_po_tambien_se_rechaza_por_api(self):
        self.registrar({"PM-urgencias": {"id": "ses-pm"}})
        with self.assertRaises(ValueError) as ctx:
            inbox.send(self.root, "PO-costos", "PM-x", "[aviso] hola")
        self.assertIn("PO", str(ctx.exception))
        self.assertFalse(os.path.exists(os.path.join(self.root, "PO-costos.md")))

    def test_destinos_validos_se_siguen_escribiendo(self):
        self.registrar({"PM-urgencias": {"id": "ses-pm"}})
        for to in ("PM-urgencias", "PO"):
            with self.subTest(to=to):
                code, err = self.cli(to)
                self.assertEqual((code, err), (0, ""))
                self.assertEqual([m.sender for m in inbox.messages(self.root, to)], ["PM-x"])
        os.makedirs(os.path.join(self.root, ".lanzar"))
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"ticket": "X-1", "session": "ses-dev"}) + "\n")
        with mock.patch.object(inbox, "_dev_buzon_vivo", return_value=True):
            code, err = self.cli("dev-X-1")
        self.assertEqual((code, err), (0, ""))
        self.assertEqual([m.sender for m in inbox.messages(self.root, "dev-X-1")], ["PM-x"])

    def test_send_a_pm_o_rol_no_consulta_ningun_dev(self):
        """Rojo sin el fix: con 49 buzones dev-* cada send a un PM consultaba el
        puerto por cada uno y tardaba minutos (2026-11-26 22:3x)."""
        self.registrar({"PM-urgencias": {"id": "ses-pm"}})
        for i in range(3):
            open(os.path.join(self.root, f"dev-T-{i}.md"), "w").close()
        prohibido = AssertionError("send a un PM/rol no debe consultar devs")
        with mock.patch.object(inbox, "_dev_buzon_vivo", side_effect=prohibido):
            for to in ("PM-urgencias", "PO"):
                with self.subTest(to=to):
                    self.assertEqual(self.cli(to), (0, ""))
            # Destino inválido: falla al tiro, sin consultar devs para sugerir
            # (rojo sin el fix: un send a `check` colgó 29 min, 2026-11-26).
            code, err = self.cli("check")
        self.assertNotEqual(code, 0)
        self.assertIn("sin sesión registrada ni rol válido", err)
        self.assertFalse(os.path.exists(os.path.join(self.root, "check.md")))

    def test_sin_pedido_vivo_el_dev_se_rechaza(self):
        code, err = self.cli("dev-X-1")
        self.assertNotEqual(code, 0)
        self.assertIn("dev terminado: usa inbox.py lanzar", err)
        self.assertFalse(os.path.exists(os.path.join(self.root, "dev-X-1.md")))

    def test_registro_ilegible_falla_cerrado(self):
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            f.write("{esto no es json")
        code, err = self.cli("PM-urgencias")
        self.assertNotEqual(code, 0)
        self.assertIn("no se puede leer el registro de sesiones", err)
        self.assertFalse(os.path.exists(os.path.join(self.root, "PM-urgencias.md")))

    def test_sin_registro_el_buzon_libre_sigue_como_antes(self):
        code, err = self.cli("codex")
        self.assertEqual((code, err), (0, ""))
        self.assertEqual([m.sender for m in inbox.messages(self.root, "codex")], ["PM-x"])


if __name__ == "__main__":
    unittest.main()
