"""PM-RUIDO: semillas del ticket Rust equivalente (M-2792).

Dos candados: (1) el ruteo rechaza pedir dos veces una firma que `registrar-pr`
ya avisó para el mismo pr/head; (2) el hook y el wake entregan un `ack` que
cubre también los mensajes ya anunciados, sin cerrar lo que exige acción.
Unitarios puros: buzones en tempdir y dobles, sin red ni procesos.
"""
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, HERE)

import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import wakeup.wake as despertar  # noqa: E402
import wakeup.wake_core as nucleo  # noqa: E402

A = "a" * 40
B = "b" * 40


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.project = Path(self.tmp.name)
        (self.project / ".agent-relay").mkdir()
        (self.project / ".agent-relay" / "proyecto.toml").write_text(
            '[roles.po]\nbuzon = "PO"\n[roles.tecnica]\nbuzon = "claude"\n',
            encoding="utf-8")
        self.root = str(self.project / "inbox")
        os.makedirs(self.root)
        parche = mock.patch.object(inbox.proyectos, "suelto")
        parche.start()
        self.addCleanup(parche.stop)

    def aviso(self, objeto=f"org/repo#1022", head=A, mid="M-1", buzon="PO",
              read=None):
        """Fila viva del aviso que `registrar-pr` dejó en el buzón de firma."""
        fila = inbox.Message(mid, "registrar-pr", "2026-12-03 13:00 -0300",
                             f"[encargo] PR lista [pr:{objeto}@{head}]", read or "unread")
        ruta = Path(self.root, f"{buzon}.md")
        ruta.write_text(inbox.HEADER.format(pm=buzon) + fila.row() + "\n", encoding="utf-8")
        with open(Path(self.root, ruteo._INDICE), "a", encoding="utf-8") as f:
            f.write(json.dumps({"clase": "firma", "objeto": objeto, "head": head,
                                "mid": mid, "buzon": buzon}) + "\n")

    def filas(self, buzon="PO"):
        return inbox.messages(self.root, buzon)


class FirmaDuplicada(Base):
    TEXTO = (f"[decisión] M-2828: VIGIA-NO-ESCALA registrado (PR #1022, "
             f"head {A[:8]} verificado). Queda a tu firma para mergear.")

    def test_firma_con_aviso_vigente_se_rechaza_sin_segundo_mensaje(self):
        self.aviso()
        antes = Path(self.root, "PO.md").read_bytes()
        with self.assertRaisesRegex(ValueError, "registrar-pr ya avisó al PO"):
            inbox.send(self.root, "PO", "PM-urgencias", self.TEXTO)
        self.assertEqual(Path(self.root, "PO.md").read_bytes(), antes)
        self.assertEqual(len(self.filas()), 1)

    def test_token_canonico_tambien_se_rechaza(self):
        self.aviso(objeto="mcalza96/agent-relay#77", head=B)
        texto = ("[decisión] SKILL-SIGUE-MERGE registrado "
                 f"[pr:mcalza96/agent-relay#77@{B[:12]}]; queda a tu firma")
        with self.assertRaisesRegex(ValueError, "registrar-pr ya avisó al PO"):
            inbox.send(self.root, "PO", "PM-urgencias", texto)

    def test_firma_sin_aviso_pasa_como_hoy(self):
        self.assertEqual(inbox.send(self.root, "PO", "PM-urgencias", self.TEXTO), "M-1")
        self.assertEqual(len(self.filas()), 1)

    def test_aviso_ya_leido_pasa_como_hoy(self):
        self.aviso(read="2026-12-03 13:05 -0300")
        self.assertEqual(inbox.send(self.root, "PO", "PM-urgencias", self.TEXTO), "M-2")
        self.assertEqual(len(self.filas()), 2)

    def test_sin_peticion_de_firma_pasa_como_hoy(self):
        self.aviso()
        texto = f"[decisión] M-1: PR #1022, head {A[:8]} ya está firmada"
        self.assertEqual(inbox.send(self.root, "PO", "PM-urgencias", texto), "M-2")


class BuzonesSinMarcar(Base):
    def setUp(self):
        super().setUp()
        self.pm = "PM-x"

    def test_wake_da_ack_de_nuevos_y_ya_anunciados(self):
        self.assertEqual(inbox.send(self.root, self.pm, "check",
                                    "[encargo] M-1 viejo {clase:resultado}"), "M-1")
        self.assertEqual(inbox.send(self.root, self.pm, "PM-y",
                                    "[bloqueo] M-2 atascado"), "M-2")
        nucleo.registrar(self.root, self.pm, "woke ses-1 for M-1 M-2")
        self.assertEqual(inbox.send(self.root, self.pm, "PM-y",
                                    "[encargo] M-3 nuevo"), "M-3")
        aviso = str(despertar.aviso_wake(self.root, self.pm, "ses-1"))
        self.assertIn("siguen sin ack: M-1, M-2", aviso)
        self.assertIn("ack", aviso)
        for mid in ("M-1", "M-2", "M-3"):
            self.assertIn(mid, aviso.split("Tras actuar:")[-1])

    def test_hook_da_ack_de_los_ya_anunciados(self):
        self.assertEqual(inbox.send(self.root, self.pm, "PM-y",
                                    "[bloqueo] M-1 sigue vivo"), "M-1")
        nucleo.registrar(self.root, self.pm, "woke ses-1 for M-1")
        out = despertar.texto_pending(self.root, self.pm, sesion="ses-1")
        self.assertIn("ya en tu historial: M-1", out)
        self.assertIn(f"ack {self.root} {self.pm} M-1", out)
        self.assertTrue(self.filas(self.pm)[0].unread)

    def test_bloqueo_de_persona_no_se_cierra(self):
        self.assertEqual(inbox.send(self.root, self.pm, "PM-y",
                                    "[bloqueo] M-1 atascado"), "M-1")
        nucleo.registrar(self.root, self.pm, "woke ses-1 for M-1")
        despertar.texto_pending(self.root, self.pm, sesion="ses-1")
        despertar.aviso_wake(self.root, self.pm, "ses-1")
        self.assertTrue(self.filas(self.pm)[0].unread)
        self.assertIn("M-1", despertar.texto_pending(self.root, self.pm, sesion="ses-1"))


if __name__ == "__main__":
    unittest.main()
