"""COLA-REUBICA-SOLO-CONFLICTO · reubicar no pone al día una PR registrada con fusión limpia.

Los criterios 1 a 3 (git real) viven en Rust: `crates/relay-cli/tests/reubicar_cli.rs`.
El 4 usa dobles, como `test_merge_rechazo_fila`.
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from worktree import close as dw_cierre  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

SHA = "a" * 40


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
