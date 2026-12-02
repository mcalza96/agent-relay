"""COLA-REUBICA-SOLO-CONFLICTO · reubicar no pone al día una PR registrada con fusión limpia.

Rojo sin el fix: el criterio 1 reubicaba igual y el recibo y el HEAD cambiaban.
Los criterios 1 a 3 reutilizan la fixture de `test_dev_worktree`: el git real
vive en el fixture, los asserts solo leen recibos y helpers. El 4 usa dobles,
como `test_merge_rechazo_fila`.
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from worktree import close as dw_cierre; from worktree import delivery as dw_entrega; from worktree import state as dw_nucleo  # noqa: E402
from dw_fixture import DevWorktreeFixture  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

PR = 17
SHA = "a" * 40


@integracion
@lento('fixture con git real: worktrees, entrega y reubica en repos temporales')
class ColaReubicaSoloConflictoTest(DevWorktreeFixture, unittest.TestCase):
    """Criterios 1 a 3: misma escena, con y sin `pr` en el recibo."""

    def reubicar(self, entry, modo=None):
        """El mismo helper que `DevWorktreeTest.reubicar` (:604)."""
        return dw_cierre.rebase(str(self.root), entry['id'], str(self.database), modo)

    def _escenario(self, pr, archivo='otro.txt'):
        """T-2 entregada (con o sin PR) y T-1 integrada en origin/main."""
        a = self.launch('T-1--PM-test--001')
        b = self.launch('T-2--PM-test--002')
        sha_a = self.commit(a, 'versión A')
        sha_b = self.commit_archivo(b, archivo, 'B\n')
        dw_entrega.deliver(str(self.root), a['id'], sha_a, a['directory'])
        dw_entrega.deliver(str(self.root), b['id'], sha_b, b['directory'])
        if pr is not None:
            # Registrar antes de mover main: `registrar-pr` rechazaría un head
            # atrasado con conflicto, y aquí el conflicto se juzga al reubicar.
            # A no se registra: solo mueve origin/main para dejar a B atrasada.
            self.register_pr(b, sha_b, pr=pr,
                             sin_rojo='el fixture no agrega tests: la prueba es del flujo de reubicar')
        self.integrate(a)
        return b, sha_b

    def test_criterio1_pr_registrada_fusion_limpia_no_reubica(self):
        b, _ = self._escenario(pr=PR)
        recibo = dw_nucleo.receipt(str(self.root), b['id'])
        antes = recibo.read_text(encoding='utf-8')
        head = self.rev('HEAD', entry=b)
        with self.assertRaisesRegex(ValueError, 'no hace falta reubicar'):
            self.reubicar(b)
        self.assertEqual(recibo.read_text(encoding='utf-8'), antes)
        self.assertEqual(self.rev('HEAD', entry=b), head)
        self.assertNotIn('reubicando', json.loads(antes))

    def test_criterio2_sin_pr_reubica_como_hoy(self):
        b, sha_b = self._escenario(pr=None)
        data = self.reubicar(b)
        self.assertNotEqual(data['commit'], sha_b)
        self.assertEqual(data['reubicada'][0]['desde'], sha_b)
        self.assertNotIn('reubicando', data)
        self.assertEqual(self.rev('HEAD', entry=b), data['commit'])

    def test_criterio3_con_pr_y_conflicto_sigue_informando_conflicto(self):
        b, sha_b = self._escenario(pr=PR, archivo='resultado.txt')
        with self.assertRaisesRegex(ValueError, 'conflicto'):
            self.reubicar(b)
        pendiente = json.loads(dw_nucleo.receipt(str(self.root), b['id']).read_text())
        self.assertEqual(pendiente['commit'], sha_b)
        self.assertEqual(pendiente['reubicando']['desde'], sha_b)


class RechazoHeadMovidoTest(unittest.TestCase):
    """Criterio 4: la etiqueta del rechazo por head movido, sin git ni gh."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = base / 'buzon'
        (self.root / '.lanzar').mkdir(parents=True)
        self.project = base / 'app'
        self.project.mkdir()
        self.gestion = base / 'gestion'
        (self.gestion / '.sesiones').mkdir(parents=True)
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n', encoding='utf-8')

    def test_head_cambio_durante_gate_deja_motivo_head_movido(self):
        dw_cierre._rechazo_merge(
            ValueError('el head del PR #7 cambió durante el gate'),
            {'project': str(self.project), 'ticket': 'T-1'},
            {'pr': 7, 'pr_head': SHA}, 7, SHA, str(self.root))
        ruta = self.gestion / '.sesiones' / 'gates.jsonl'
        filas = [json.loads(linea) for linea in ruta.read_text(encoding='utf-8').splitlines()]
        self.assertEqual(len(filas), 1)
        self.assertEqual(filas[0]['motivo'], 'head-movido')
        self.assertEqual(filas[0]['etapa'], 'mergear')
        self.assertEqual(filas[0]['resultado'], 'rechazo')


if __name__ == "__main__":
    unittest.main()
