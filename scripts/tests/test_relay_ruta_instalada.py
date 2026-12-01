"""RELAY-RUTA-INSTALADA: una instantánea del gate no se filtra a citas ni consumidores.

Caso real (2026-11-29): el `relay.py lanzar` vivo corría
`~/.agent-relay/skill/2a7c6a220475/` (18:51) a las 21:50, porque los mensajes
citaban la ruta de la instantánea y los consumidores la heredaban; el arreglo
de la #776 (20:44) nunca llegó al lanzador.
"""
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from dist import install  # noqa: E402
import core.projects as proyectos
import cli.relay as relay
from core import paths


class RelayRutaInstaladaTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        raiz = Path(self.tmp.name)
        self.base = raiz / "casa"
        self.instantanea = self.base / "skill" / "2a7c6a220475" / "scripts/cli/relay.py"
        self.instalada = raiz / "skills" / "scrum-kanban-agents" / "scripts/cli/relay.py"
        for archivo in (self.instantanea, self.instalada):
            archivo.parent.mkdir(parents=True)
            archivo.write_text("")

    def tearDown(self):
        self.tmp.cleanup()

    def _con(self, propia, instalada_dir):
        return (mock.patch.object(paths, "ruta_vieja", return_value=propia),
                mock.patch.object(proyectos, "base", return_value=str(self.base)),
                # CORTE-CAPAS-CORE: `skill_dir` ya vive en `core.paths`.
                mock.patch.object(paths, "skill_dir", return_value=instalada_dir))

    def test_desde_instantanea_cita_la_skill_instalada(self):
        a, b, c = self._con(self.instantanea, self.instalada.parent.parent)
        with a, b, c:
            self.assertEqual(relay.ruta(), self.instalada)
            cita = relay.cita("dw", "x")
            self.assertNotIn("/skill/2a7c6a220475/", cita)
            self.assertIn(str(self.instalada), cita)
            self.assertEqual(relay.invoca_consumidor("lanzar")[1], str(self.instalada))

    def test_fuera_de_instantanea_queda_igual(self):
        checkout = Path(self.tmp.name) / "repo" / "scripts/cli/relay.py"
        a, b, c = self._con(checkout, self.instalada.parent.parent)
        with a, b, c:
            self.assertEqual(relay.ruta(), checkout)

    def test_sin_skill_instalada_conserva_la_propia(self):
        a, b, c = self._con(self.instantanea, Path(self.tmp.name) / "no-existe")
        with a, b, c:
            self.assertEqual(relay.ruta(), self.instantanea)


if __name__ == "__main__":
    unittest.main()
