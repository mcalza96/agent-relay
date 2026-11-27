"""CIERRA-TRAILER: una PR directa cierra su fila con `Cierra: <TICKET>` en main.

2026-11-26: VEREDICTO-UN-JUEZ se entregó por PR directa (#486, sin pedido ni
recibo) y su fila quedó pending para siempre, saliendo como lanzable.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import proyectos  # noqa: E402
import cierra_trailer  # noqa: E402
import status  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


@integracion
@lento("repo git temporal con origin/main")
class CierraTrailerTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = os.path.join(tmp.name, "repo")
        self.gr = os.path.join(tmp.name, "gestion")
        os.makedirs(self.gr)
        self.git("init", "-q", "-b", "main", self.repo, cwd=tmp.name)
        self.git("config", "user.email", "t@example.invalid")
        self.git("config", "user.name", "T")
        registro = [{"repo": self.repo, "gestion": self.gr}]
        p = mock.patch.object(proyectos, "lista", return_value=registro)
        p.start()
        self.addCleanup(p.stop)

    def git(self, *args, cwd=None):
        subprocess.run(["git", *args], cwd=cwd or self.repo, check=True, capture_output=True)

    def commit_en_main(self, mensaje):
        self.git("commit", "-q", "--allow-empty", "-m", mensaje)
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")

    def test_trailer_cierra_la_fila(self):
        self.commit_en_main("X parte final\n\nCierra: TICKET-X\n")
        self.assertTrue(cierra_trailer.cerrado("TICKET-X", self.gr))

    def test_mencion_sin_trailer_no_cierra(self):
        self.commit_en_main("TICKET-X parte 2: Cierra: TICKET-X en el título no cuenta")
        self.assertFalse(cierra_trailer.cerrado("TICKET-X", self.gr))

    def test_otro_ticket_no_cierra(self):
        self.commit_en_main("Y\n\nCierra: TICKET-Y\n")
        self.assertFalse(cierra_trailer.cerrado("TICKET-X", self.gr))

    def test_estado_derivado_closed_sin_recibos(self):
        self.commit_en_main("X\n\nCierra: TICKET-X\n")
        with mock.patch.object(status, "recibos", return_value=[]), \
             mock.patch("inbox.launch_records", return_value=[]):
            self.assertEqual(status.estado_derivado("TICKET-X", self.gr, root=self.gr, celda="pending"),
                             "closed")


if __name__ == "__main__":
    unittest.main()
