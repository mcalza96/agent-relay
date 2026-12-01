"""Split del fixture de dev_worktree: módulo lineas. Tests movidos con texto idéntico."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw_fixture import (DevWorktreeFixture, DevWorktreeHelpers, HarnessEstadoFixture, Path, _BASE, _FIXTURE_TEMPS, _HUERFANOS_SIMULADOS, _PLANTILLA, _PLANTILLAS, _congelar_prefijo, _construir_base, _fixture_base, _junit_falso, _parchear, _restaurar_copia, dw, dw_cierre, dw_entrega, dw_gate, dw_lineas, dw_nucleo, dw_preview, dw_registro, gate_cola, harness, inbox, install, integracion, json, os, patch, pr_watch, repo_base, salta_en_rapido, shutil, subprocess, sys, tempfile, unittest, wake_nucleo, worktree_fixture)  # noqa: F401 -- dobles y fixtures en una sola copia
from worktree import lines as dw_lineas  # noqa: F401 -- ancla de la selección incremental

@salta_en_rapido
class DevWorktreeLineasTest(DevWorktreeFixture, DevWorktreeHelpers, unittest.TestCase):
    def test_linea_completa_un_pr_y_cierre_por_ascendencia(self):
        ln, e1, t1 = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        self.assertEqual(self.git('rev-parse', 'pm/repost'), self.git('rev-parse', 'main'))
        self.assertEqual(dw_lineas.integrate(str(self.root), e1['id'], str(self.database))['linea_integrada'],
                         self.git('rev-parse', 'pm/repost'))
        # El siguiente dev parte de la línea, con el trabajo del anterior ya integrado.
        e2 = self.launch('T-2--PM-test--002', linea='repost')
        self.assertEqual(e2['base'], self.git('rev-parse', 'pm/repost'))
        Path(e2['directory'], 'otro.txt').write_text('dos\n')
        self.git('add', 'otro.txt', repo=e2['directory'])
        self.git('commit', '-qm', 'segundo', repo=e2['directory'])
        t2 = self.git('rev-parse', 'HEAD', repo=e2['directory'])
        dw_entrega.deliver(str(self.root), e2['id'], t2, e2['directory'])
        dw_lineas.integrate(str(self.root), e2['id'], str(self.database))
        # Otro PM avanza main; la línea lo trae con merge sin reescribir los SHA entregados.
        (self.project/'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt'); self.git('commit', '-qm', 'ajeno'); self.git('push', '-q', 'origin', 'main')
        synced = dw_lineas.sync_line(str(self.root), 'repost')
        for sha in (t1, t2, self.git('rev-parse', 'main')):
            self.git('merge-base', '--is-ancestor', sha, synced['head'])
        # Un solo PR: su head es la línea y contiene ambas entregas.
        head = self.git('rev-parse', 'pm/repost')
        for e in (e1, e2):
            worktree_fixture.revisar_ok(str(self.root), e['id'], head)
            self.register_pr(e, head, branch='pm/repost', linea=True)
            dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        # Dueño 2026-11-16: el PR de la línea entra por mergear, como todo lo demás (gh pr merge
        # queda bloqueado en la guarda).
        antes = self.main_remoto()
        self.gh_extra = self.gh_fila
        result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertTrue(self.en_main_remoto(head))  # el head de la línea entró con la fila
        self.assertNotEqual(self.main_remoto(), antes)
        avisos = inbox.messages(str(self.root), 'PM-test')
        # GATE-COLA: el worker avisa sus gates y el merge avisa el integrado.
        self.assertEqual(sum('línea repost integrada: PR #1' in a.text for a in avisos), 1)
        self.assertEqual(result['cerrados'], [e1['id'], e2['id']])
        self.assertIn('closed', result)
        self.assertFalse(Path(ln['directory']).exists())
        self.assertEqual(self.git('branch', '--list', 'pm/repost'), '')
        for e in (e1, e2):
            self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())['status'], 'closed')
            self.assertFalse(Path(e['directory']).exists())
        # Retirada físicamente: la rama ya no existe, así que no admite más devs.
        with self.assertRaises(ValueError):
            self.launch('T-3--PM-test--003', linea='repost')

    def test_integrar_exige_pedido_de_linea(self):
        e, _ = self.prefijo_entregado()
        with self.assertRaisesRegex(ValueError, 'no se lanzó en una línea'):
            dw_lineas.integrate(str(self.root), e['id'], str(self.database))

    def test_registrar_pr_por_pedido_con_linea_rechaza_y_deriva_a_linea(self):
        """Candado línea obligatoria: el PR de un pedido con línea se registra por línea, no por pedido."""
        _, e, _ = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        dw_lineas.integrate(str(self.root), e['id'], str(self.database))
        head = self.git('rev-parse', 'pm/repost')
        path = dw_nucleo.receipt(str(self.root), e['id']); before = path.read_bytes()
        with self.assertRaisesRegex(ValueError, r'registrar-pr .* --linea repost --pr 1 --sha'):
            dw_registro.register_pr(str(self.root), e['id'], 1, head)
        self.assertEqual(before, path.read_bytes())
        data = self.register_pr(e, head, branch='pm/repost', linea=True)
        self.assertEqual(data['pr_head'], head)

    def test_pm_line_una_linea_por_pm(self):
        # Sin --linea, lanzar usa la línea del PM: la abre la primera vez y la reusa después.
        self.assertEqual(dw_lineas.pm_line(str(self.root), 'PM-test', str(self.project)), 'test')
        self.assertEqual(self.git('rev-parse', '--abbrev-ref', 'pm/test'), 'pm/test')
        self.assertEqual(dw_lineas.pm_line(str(self.root), 'PM-test', str(self.project)), 'test')
        self.abrir_linea('repost')
        with self.assertRaisesRegex(ValueError, 'varias líneas abiertas'):
            dw_lineas.pm_line(str(self.root), 'PM-test', str(self.project))

    def test_tope_de_la_linea(self):
        _, e1, _ = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        e2, _ = self.entregar_en_linea('T-2--PM-test--002', text='otro')
        with patch.object(dw_lineas, 'TOPE_LINEA', 1):
            dw_lineas.integrate(str(self.root), e1['id'], str(self.database))
            with self.assertRaisesRegex(ValueError, 'tope de 1'):
                dw_lineas.integrate(str(self.root), e2['id'], str(self.database))

    def test_squash_de_la_linea_no_cierra_en_falso(self):
        _, e, _ = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        dw_lineas.integrate(str(self.root), e['id'], str(self.database))
        self.git('merge', '-q', '--squash', 'pm/repost'); self.git('commit', '-qm', 'squash')
        with self.assertRaisesRegex(ValueError, 'merge commit'):
            dw_lineas.close_line(str(self.root), 'repost', self.git('rev-parse', 'main'), str(self.database))
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())['status'], 'delivered')

    def test_linea_de_otro_pm_se_rechaza(self):
        dw_lineas.open_line(str(self.root), 'repost', 'PM-otro', str(self.project))
        with self.assertRaisesRegex(ValueError, 'otro PM'):
            self.launch('T-1--PM-test--001', linea='repost')
        with self.assertRaisesRegex(ValueError, 'ya es de PM-otro'):
            self.abrir_linea()

    def test_pm_sin_sesion_registrada_recibe_el_comando_que_la_crea(self):
        # 2026-11-18: el PO creyó que solo podía adoptar sesiones y le pidió al dueño abrir un PM.
        import messaging.mailbox as inbox
        crear = r'Créala tú, no se le pide al dueño: python3 .* wake --pm .* PM-nuevo --repo '
        with self.assertRaisesRegex(ValueError, crear):
            dw_lineas.open_line(str(self.root), 'nueva', 'PM-nuevo', str(self.project))
        prompt = self.base/'prompt.md'; prompt.write_text('TO: dev T-1\nhaz T-1\n')
        with self.assertRaisesRegex(ValueError, crear):  # lanzar sin --linea abre la línea del PM
            inbox.lanzar(str(self.root), 'PM-nuevo', 'T-1', str(prompt), project=str(self.project))
        self.assertFalse((self.root/'.lineas'/'nueva.json').exists())
        self.assertEqual(self.git('branch', '--list', 'pm/nueva', 'pm/nuevo'), '')

    def test_line_requests_descartado_no_bloquea_cierre(self):
        """D-319: un recibo descartado con linea_integrada no cuenta como pendiente y no bloquea busy ni close_line."""
        ln, e1, _ = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        dw_lineas.integrate(str(self.root), e1['id'], str(self.database))
        e2 = self.launch('T-2--PM-test--002', linea='repost')
        sha2 = self.commit(e2, 'descartado')
        dw_entrega.deliver(str(self.root), e2['id'], sha2, e2['directory'])
        path2 = dw_nucleo.receipt(str(self.root), e2['id'])
        data2 = json.loads(path2.read_text())
        data2.update(status='descartado', linea_integrada=sha2, motivo='test D-319', linea='repost')
        path2.write_text(json.dumps(data2))
        pendientes = dw_lineas.line_requests(str(self.root), 'repost')
        self.assertEqual([d['id'] for d in pendientes], [e1['id']])
        busy = [d['id'] for d in dw_lineas.line_requests(str(self.root), 'repost') if d.get('linea_integrada')]
        self.assertEqual(busy, [e1['id']])
        import shutil
        shutil.rmtree(e2['directory'])
        self.register_pr(e1, self.git('rev-parse', 'pm/repost'), branch='pm/repost', linea=True)
        dw_preview.register_preview(str(self.root), e1['id'], 1, None, None, None, None)
        self.git('checkout', 'main')
        self.git('merge', '--no-ff', '-m', 'Merge PM line repost', 'pm/repost')
        integrada = self.git('rev-parse', 'main')
        worktree_fixture.integrar_en_remoto(self.project, integrada, main_local=integrada)
        result = dw_lineas.close_line(str(self.root), 'repost', integrada, str(self.database))
        self.assertEqual(result['cerrados'], [e1['id']])
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e2['id']).read_text())['status'], 'descartado')

    def test_close_line_acepta_sha_ancestro_sin_suites(self):
        # M-154 (caso dream-f8): cerrar --linea X --sincronizar con un SHA
        # ancestro de main que contiene el merge cierra sin correr suites.
        _, e1, _ = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        dw_lineas.integrate(str(self.root), e1['id'], str(self.database))
        self.register_pr(e1, self.git('rev-parse', 'pm/repost'), branch='pm/repost', linea=True)
        dw_preview.register_preview(str(self.root), e1['id'], 1, None, None, None, None)
        self.git('checkout', 'main')
        self.git('merge', '--no-ff', '-m', 'Merge PM line repost', 'pm/repost')
        viejo = self.git('rev-parse', 'main')
        (self.project / 'ajeno.txt').write_text('avance posterior\n')
        self.git('add', 'ajeno.txt'); self.git('commit', '-qm', 'avance posterior')
        self.git('push', '-q', 'origin', 'main')
        self.assertNotEqual(self.git('rev-parse', 'main'), viejo)
        with patch.object(dw_cierre, 'gate',
                          side_effect=AssertionError('cerrar no corre el gate')) as gate:
            result = dw_lineas.close_line(str(self.root), 'repost', viejo, str(self.database),
                                   synchronize=True)
        gate.assert_not_called()
        self.assertEqual((result['closed'], result['cerrados']), (viejo, [e1['id']]))
        self.assertFalse(Path(e1['directory']).exists())

@salta_en_rapido
class LineaRevertTest(unittest.TestCase):
    """Candados LINEA-REVERT: cerrar sin merge o descartar revierte la integra en la línea."""
    setUp, tearDown = DevWorktreeFixture.setUp, DevWorktreeFixture.tearDown
    gh, git, launch, commit = DevWorktreeFixture.gh, DevWorktreeFixture.git, DevWorktreeFixture.launch, DevWorktreeFixture.commit
    prefijo, prefijo_linea = DevWorktreeFixture.prefijo, DevWorktreeFixture.prefijo_linea

    def status(self, lane):
        epic = self.root.parent / 'epic-x'
        epic.mkdir(exist_ok=True)
        (epic / 'STATUS.md').write_text('| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n'
                                        + (f'| T-1 mapeo | {lane} | — | in progress | dev | — | 2026-11-17 |\n' if lane else ''))

    def reporte(self):
        path = self.root.parent / 'epic-x' / 'T-1-reporte.md'
        path.write_text('# T-1\n\n| archivo | fila |\n')
        return str(path)

    def abrir_linea(self, name='repost'):
        return dw_lineas.open_line(str(self.root), name, 'PM-test', str(self.project))

    def entregar_en_linea(self, request, name='repost', text=None):
        e = self.launch(request, linea=name)
        sha = self.commit(e, text or request)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        return e, sha

    def test_cerrar_sin_merge_revierte_integra_y_deja_dif_limpio(self):
        ln, e, _ = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        self.status('solo lectura')
        dw_lineas.integrate(str(self.root), e['id'], str(self.database))
        antes = self.git('rev-parse', 'pm/repost')
        self.assertNotEqual(self.git('diff', 'main', 'pm/repost'), '')
        data = dw_cierre.close_sin_merge(str(self.root), e['id'], self.reporte(), str(self.database))
        self.assertEqual((data['status'], data['sin_merge']), ('closed', True))
        self.assertNotEqual(self.git('rev-parse', 'pm/repost'), antes)
        self.assertIn('Revierte integra', self.git('log', '--format=%s', '-n', '1', 'pm/repost'))
        self.assertEqual(self.git('diff', 'main', 'pm/repost'), '')
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'], self.git('branch', '--list'))
        self.assertTrue(Path(ln['directory']).exists())

    def test_sin_linea_cerrar_y_descartar_no_tocan_la_linea(self):
        ln, e1, _ = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        self.status('solo lectura')
        dw_lineas.integrate(str(self.root), e1['id'], str(self.database))
        head = self.git('rev-parse', 'pm/repost')
        e2 = self.launch('T-2--PM-test--002')
        dw_cierre.close_sin_merge(str(self.root), e2['id'], self.reporte(), str(self.database))
        self.assertEqual(self.git('rev-parse', 'pm/repost'), head)
        e3 = self.launch('T-3--PM-test--003')
        dw_entrega.deliver(str(self.root), e3['id'], self.commit(e3, 'tres'), e3['directory'])
        result = dw_cierre.descartar(str(self.root), e3['id'], 'no va', str(self.database))
        self.assertEqual(result['status'], 'descartado')
        self.assertEqual(self.git('rev-parse', 'pm/repost'), head)
        self.assertTrue(Path(ln['directory']).exists())
        self.assertIn('pm/repost', self.git('branch', '--list'))

    def test_revert_en_conflicto_aborta_linea_intacta_y_avisa(self):
        ln, e1, _ = self.prefijo_linea('repost', 'uno', 'T-1--PM-test--001', integrar=False)
        self.status('solo lectura')
        dw_lineas.integrate(str(self.root), e1['id'], str(self.database))
        e2, _ = self.entregar_en_linea('T-2--PM-test--002', text='dos')
        dw_lineas.integrate(str(self.root), e2['id'], str(self.database))
        head = self.git('rev-parse', 'pm/repost')
        with self.assertRaisesRegex(ValueError, 'conflicto.*línea intacta'):
            dw_cierre.close_sin_merge(str(self.root), e1['id'], self.reporte(), str(self.database))
        self.assertEqual(self.git('rev-parse', 'pm/repost'), head)
        self.assertEqual(self.git('status', '--porcelain', repo=ln['directory']), '')
        avisos = [m.text for m in inbox.messages(str(self.root), 'PM-test')]
        self.assertTrue(any('[bloqueo]' in a and 'resultado.txt' in a for a in avisos), avisos)
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e1['id']).read_text())['status'], 'delivered')
        self.assertTrue(Path(e1['directory']).exists())

    def test_retomar_tras_pausa_reintegra_por_integrar(self):
        _, e, _ = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        self.status('solo lectura')
        dw_lineas.integrate(str(self.root), e['id'], str(self.database))
        self.assertNotEqual(self.git('diff', 'main', 'pm/repost'), '')
        entry = dw_nucleo._entry(str(self.root), e['id'])
        dw_lineas.revertir_integra(str(self.root), entry, 'en pausa')
        self.assertEqual(self.git('diff', 'main', 'pm/repost'), '')
        data = dw_lineas.integrate(str(self.root), e['id'], str(self.database))
        self.assertIn('Reintegra', self.git('log', '--format=%s', '-n', '1', 'pm/repost'))
        self.assertNotEqual(self.git('diff', 'main', 'pm/repost'), '')
        self.assertEqual(data['linea_integrada'], self.git('rev-parse', 'pm/repost'))
