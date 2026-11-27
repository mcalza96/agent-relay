"""Candado del repo plantilla: un clon nunca comparte estado con otro.

Antes del helper, cada test hacía su propio `git init`; con la plantilla, un
fallo de aislamiento (clonar con hardlinks al `.git` o reutilizar el directorio)
haría que un commit del test anterior apareciera en el siguiente y enmascarara
el candado que el test quería probar.
"""
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
import repo_base  # noqa: E402


@integracion
@lento('git real: el candado exige commits en dos clones aislados')
class RepoBaseAislamientoTest(unittest.TestCase):
    def test_commit_en_un_clon_no_aparece_en_el_siguiente(self):
        plantilla, _ = repo_base.plantilla()
        with tempfile.TemporaryDirectory(prefix='repo-base-candado-') as tmp:
            a, b = Path(tmp) / 'a', Path(tmp) / 'b'
            sha = repo_base.clonar(a)
            self.assertEqual(repo_base.ejecutar(a, 'rev-parse', 'HEAD'), sha)
            (a / 'aislado.txt').write_text('solo en A\n')
            repo_base.ejecutar(a, 'add', 'aislado.txt')
            repo_base.ejecutar(a, '-c', 'user.name=T', '-c', 'user.email=t@t',
                               'commit', '-qm', 'aislado')
            propio = repo_base.ejecutar(a, 'rev-parse', 'HEAD')
            self.assertNotEqual(propio, sha)

            self.assertEqual(repo_base.clonar(b), sha)
            self.assertEqual(repo_base.ejecutar(b, 'rev-parse', 'HEAD'), sha)
            self.assertNotEqual(repo_base.ejecutar(b, 'rev-parse', 'HEAD'), propio)
            self.assertFalse((b / 'aislado.txt').exists())
            # La plantilla tampoco vio el commit del clon.
            self.assertEqual(repo_base.ejecutar(plantilla, 'rev-parse', 'HEAD'), sha)
