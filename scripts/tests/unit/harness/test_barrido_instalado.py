"""Candados BARRIDO-INSTALADO: `check` avisa del proyecto sin barrido.

La respuesta la da el puerto (doble que dice «no instalado» / «instalado»);
el nucleo solo imprime la línea en el diagnostico, sin tocar el veredicto.
"""
import datetime
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(__file__)
import harness  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import core.projects as proyectos  # noqa: E402

HOY = datetime.datetime(2026, 11, 24, 13, 0, tzinfo=datetime.timezone.utc)
STATUS = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
          "|---|---|---|---|---|---|---|\n")


class BarridoInstaladoTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q"))
        with open(os.path.join(self.gestion, "epic-Q", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + STATUS)
        self.repo = os.path.join(self.tmp.name, "app")
        self.db = os.path.join(self.tmp.name, "no-hay-base.db")

    def test_respuesta_del_puerto_consultajobs(self):
        """La respuesta del puerto sale de los jobs que ve en launchd."""
        bases = os.path.normpath(os.path.join(HERE, "..", "..", "..", "..", "adapters"))
        h = harness.cargar(bases, "opencode").crear(self.root)
        registrado = {self.repo: {"repo": self.repo, "gestion": self.gestion}}
        with mock.patch.object(proyectos, "leer", return_value=registrado), \
             mock.patch.object(proyectos, "jobs_cargados",
                               return_value=[proyectos.ETIQUETA_FONDO]):
            self.assertTrue(h.barrido_instalado(self.repo))
        with mock.patch.object(proyectos, "leer", return_value=registrado), \
             mock.patch.object(proyectos, "jobs_cargados", return_value=[]):
            self.assertFalse(h.barrido_instalado(self.repo))


if __name__ == "__main__":
    unittest.main()
