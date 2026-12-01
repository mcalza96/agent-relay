"""Candado INSTANTANEA-CANDADO-COMPARTIDO: la instantánea se usa con flock compartido.

Con LOCK_EX los gates concurrentes se serializaban sobre `.uso`; con LOCK_SH
conviven, y `_podar` (LOCK_EX|LOCK_NB) sigue sin borrar una instantánea en uso.
Sin red: la instantánea ya existe en un tmpdir, no se corre git archive.
"""
import fcntl
import inspect
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import core.projects as proyectos  # noqa: E402
import sweep.skill_sync as skill_al_dia  # noqa: E402

SHA = "a" * 40


class InstantaneaCandadoCompartido(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        ruta = Path(self.tmp.name) / "skill" / SHA[:12]
        ruta.mkdir(parents=True)
        self.uso = ruta / ".uso"
        for p in (patch.object(skill_al_dia, "_es_binario", return_value=False),
                  patch.object(skill_al_dia, "_skill_dir", return_value=self.tmp.name),
                  patch.object(skill_al_dia, "_corre", return_value=""),
                  patch.object(proyectos, "base", return_value=self.tmp.name)):
            p.start()
            self.addCleanup(p.stop)
        self.ruta, self.motivo, self.usar = skill_al_dia.instantanea(SHA)
        self.assertEqual(self.motivo, "")

    def test_dos_usos_concurrentes_no_se_bloquean(self):
        with self.usar:
            with open(self.uso, "a+") as f:
                # Con LOCK_EX del otro uso, LOCK_NB lanzaría BlockingIOError.
                self.assertIsNone(fcntl.flock(f, fcntl.LOCK_SH | fcntl.LOCK_NB))

    def test_podar_no_borra_en_uso(self):
        with self.usar:
            with open(self.uso, "a+") as f:
                with self.assertRaises(BlockingIOError):
                    fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)

    def test_usar_toma_compartido(self):
        src = inspect.getsource(skill_al_dia.instantanea)
        usar = src[src.index("def usar()"):]
        self.assertIn("LOCK_SH", usar)
        self.assertNotIn("LOCK_EX)", usar)


if __name__ == "__main__":
    unittest.main()
