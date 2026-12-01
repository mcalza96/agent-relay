"""COLA-REUBICA-POR-FUSION · `reubicar` fusiona origin/main en el worktree del pedido.

Criterios 1 a 3 con la fixture de git real de `test_dev_worktree`: el git vive en
el fixture, los asserts solo leen el recibo y los helpers `git`/`rev` (T1/T3).
El criterio 4 lo cubren `test_dev_worktree`, `test_cola_reubica_solo_conflicto`
y `test_estructura`, cada uno en su propio intérprete.
"""
import json
import subprocess
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from worktree import close as dw_cierre; from worktree import delivery as dw_entrega; from worktree import state as dw_nucleo  # noqa: E402
from dw_fixture import DevWorktreeFixture  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


@integracion
@lento('fixture con git real: worktrees, entrega, fusión con conflicto y reubica')
class ColaReubicaPorFusionTest(DevWorktreeFixture, unittest.TestCase):
    """Contrato del recibo y grafo de la entrega reubicada por fusión."""

    def reubicar(self, entry, modo=None):
        return dw_cierre.rebase(str(self.root), entry['id'], str(self.database), modo)

    def _conflicto(self):
        """T-2 entregada con `resultado.txt` propio y T-1 ya integrada en origin/main."""
        a = self.launch('T-1--PM-test--001')
        b = self.launch('T-2--PM-test--002')
        sha_a = self.commit(a, 'versión A')
        dw_entrega.deliver(str(self.root), a['id'], sha_a, a['directory'])
        sha_b = self.commit_archivo(b, 'resultado.txt', 'versión B\n')
        dw_entrega.deliver(str(self.root), b['id'], sha_b, b['directory'])
        self.integrate(a)
        return b, sha_b

    def es_ancestro(self, desde, head):
        """`merge-base --is-ancestor` por el helper de la fixture (sin git directo en el test)."""
        try:
            self.git('merge-base', '--is-ancestor', desde, head, repo=self.project)
        except subprocess.CalledProcessError:
            return False
        return True

    def resolver(self, entry, texto):
        """Resuelve el conflicto en el worktree por el helper de git de la fixture."""
        (Path(entry['directory']) / 'resultado.txt').write_text(texto)
        self.git('add', 'resultado.txt', repo=entry['directory'])

    def sujeto(self, entry):
        """Asunto del último commit, por el helper de git de la fixture."""
        return self.git('log', '-1', '--format=%s', repo=entry['directory'])

    def test_criterio1_entrega_original_es_primer_padre_y_ancestro(self):
        b, sha_b = self._conflicto()
        with self.assertRaisesRegex(ValueError, 'conflicto'):
            self.reubicar(b)
        self.resolver(b, 'versión A\nversión B\n')
        data = self.reubicar(b, 'continuar')
        head = self.rev('HEAD', entry=b)
        self.assertEqual(data['commit'], head)
        self.assertTrue(self.es_ancestro(sha_b, head),
                        'la entrega original no es ancestro del commit reubicado')
        self.assertEqual(self.rev('HEAD^1', entry=b), sha_b)
        self.assertEqual(self.rev('HEAD^2', entry=b), data['reubicada'][0]['sobre'])
        self.assertNotIn('reubicando', data)

    def test_criterio2_abortar_en_fusion_devuelve_la_entrega(self):
        b, sha_b = self._conflicto()
        with self.assertRaisesRegex(ValueError, 'conflicto'):
            self.reubicar(b)
        data = self.reubicar(b, 'abortar')
        self.assertEqual(self.rev('HEAD', entry=b), sha_b)
        self.assertEqual(data['commit'], sha_b)
        self.assertNotIn('reubicando', data)

    def test_criterio3_mensaje_de_la_fusion_es_el_de_linea_sincronizar(self):
        b, sha_b = self._conflicto()
        with self.assertRaisesRegex(ValueError, 'conflicto'):
            self.reubicar(b)
        self.resolver(b, 'versión A\nversión B\n')
        self.reubicar(b, 'continuar')
        sujeto = self.sujeto(b)
        self.assertTrue(sujeto.startswith('Sincroniza dev/'), sujeto)
        self.assertIn('con main', sujeto)


if __name__ == "__main__":
    unittest.main()
