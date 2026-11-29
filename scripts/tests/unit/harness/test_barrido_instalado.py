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
sys.path.insert(0, os.path.join(HERE, "..", ".."))
import harness  # noqa: E402
import inbox  # noqa: E402
import proyectos  # noqa: E402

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

    def diagnostico(self, contestacion):
        """`contestacion` es la respuesta del puerto: False/True/None."""
        with mock.patch.object(proyectos, "lista", return_value=[
                {"repo": self.repo, "gestion": self.gestion}]), \
             mock.patch.object(harness, "barrido_instalado",
                               return_value=contestacion, create=True):
            return inbox.diagnostico(self.root, today=HOY, db_path=self.db)

    def test_sin_barrido_avisa(self):
        """Doble del puerto <<no instalado>>: la línea aparece en diagnostico."""
        lineas, flags = self.diagnostico(False)
        self.assertIn(
            f"sin barrido instalado: {self.repo}; corre wake.py --instala-barrido {self.repo}",
            lineas)
        self.assertFalse([f for f in flags if "sin barrido" in f])
        self.assertNotIn("sin barrido", inbox.check(self.root, 8, today=HOY))

    def test_con_barrido_no_avisa(self):
        """Con el job cargado, ninguna línea."""
        lineas, _ = self.diagnostico(True)
        self.assertFalse([linea for linea in lineas if "sin barrido instalado:" in linea])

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
