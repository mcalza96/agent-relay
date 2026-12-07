"""Split del fixture de dev_worktree: módulo registro. Tests movidos con texto idéntico."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw_fixture import (DevWorktreeFixture, DevWorktreeHelpers, HarnessEstadoFixture, Path, _BASE, _FIXTURE_TEMPS, _HUERFANOS_SIMULADOS, _PLANTILLA, _PLANTILLAS, _congelar_prefijo, _construir_base, _fixture_base, _junit_falso, _parchear, _restaurar_copia, dw, dw_cierre, dw_entrega, dw_gate, dw_lineas, dw_nucleo, dw_registro, gate_cola, harness, inbox, install, integracion, json, os, patch, pr_watch, repo_base, salta_en_rapido, shutil, subprocess, sys, tempfile, unittest, wake_nucleo, worktree_fixture)  # noqa: F401 -- dobles y fixtures en una sola copia
from worktree import register as dw_registro  # noqa: F401 -- ancla de la selección incremental

@salta_en_rapido
class DevWorktreeRegistroTest(DevWorktreeFixture, DevWorktreeHelpers, unittest.TestCase):
    def test_registrar_pr_linea_atrasada_sin_conflicto_no_sincroniza(self):
        # SYNC-SOLO-CONFLICTO (reemplaza el punto 7.1): head atrasado sin
        # conflicto → se registra el head tal cual; la rama no recibe merge de
        # main ni push (sincronizar creaba un head nuevo y un gate de más).
        e, base = self._linea_con_entrega('repost', 'T-1--PM-test--001', 'comun.txt', 'uno\n')
        self._mock_varios_prs({1: {'branch': 'pm/repost',
                                   'sha': lambda: self.git('rev-parse', 'pm/repost')}})
        # ROJO-EN-REGISTRO: el candado verifica la autosincronización, no el
        # rojo (cubierto en test_rojo_en_registro.py): el doble lo deja pasar.
        self.assertEqual(self.register_pr(e, base, branch='pm/repost', linea=True,
                                          sin_rojo='rojo cubierto en test_rojo_en_registro.py')['pr_head'], base)
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        head_viejo = self.git('rev-parse', 'pm/repost')
        vigente = self.register_pr(e, head_viejo, branch='pm/repost', linea=True,
                                   sin_rojo='rojo cubierto en test_rojo_en_registro.py')
        self.assertEqual(vigente['pr_head'], head_viejo)
        self.assertEqual(self.git('rev-parse', 'pm/repost'), head_viejo)
        self.assertNotIn('Sincroniza pm/repost con main',
                         self.git('log', '--format=%s', '-n', '1', 'pm/repost'))
        self.assertEqual(self.git('for-each-ref', 'refs/remotes/origin/pm/repost'), '')  # sin push
