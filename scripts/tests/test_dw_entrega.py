"""Split del fixture de dev_worktree: módulo entrega. Tests movidos con texto idéntico."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw_fixture import (DevWorktreeFixture, DevWorktreeHelpers, HarnessEstadoFixture, Path, _BASE, _FIXTURE_TEMPS, _HUERFANOS_SIMULADOS, _PLANTILLA, _PLANTILLAS, _congelar_prefijo, _construir_base, _fixture_base, _junit_falso, _parchear, _restaurar_copia, dw, dw_cierre, dw_entrega, dw_gate, dw_lineas, dw_nucleo, dw_preview, dw_registro, gate_cola, harness, inbox, install, integracion, json, os, patch, pr_watch, repo_base, salta_en_rapido, shutil, subprocess, sys, tempfile, unittest, wake_nucleo, worktree_fixture)  # noqa: F401 -- dobles y fixtures en una sola copia
from worktree import delivery as dw_entrega  # noqa: F401 -- ancla de la selección incremental

@salta_en_rapido
class DevWorktreeEntregaTest(DevWorktreeFixture, DevWorktreeHelpers, unittest.TestCase):
    def test_entrega_exige_commit_nuevo_limpio_y_desde_su_worktree(self):
        e=self.launch()
        with self.assertRaises(ValueError):self.deliver(e,e['base'])
        sha=self.commit(e)
        with self.assertRaises(ValueError):dw_entrega.deliver(str(self.root),e['id'],sha,str(self.project))
        untracked=Path(e['directory'])/'pendiente.txt';untracked.write_text('sin guardar')
        with self.assertRaises(ValueError):self.deliver(e,sha)
        untracked.unlink()
        result=self.deliver(e,sha)
        self.assertEqual(result['commit'],sha)
        self.assertEqual(result['status'],'delivered')
        self.assertTrue(Path(e['directory']).exists())
        self.assertEqual(result,self.deliver(e,sha))
        self.assertEqual(dw_nucleo.receipt(str(self.root),e['id']).suffix,'.delivery')

    def test_entrega_rechaza_lo_que_se_devolvia_a_mano(self):
        # 2026-11-13: SIM-280 llevó su reporte dentro de la rama; SIM-274/276/277 entregaron
        # reportes sin el SHA real. entregar lo comprueba para todos.
        import contextlib, io
        gestion=self.root.parent
        (gestion/'epic-x/tickets').mkdir(parents=True)
        (gestion/'epic-x/tickets/T-1.md').write_text('# T-1\n')
        e=self.launch()
        copia=Path(e['directory'])/'epic-x/tickets/T-1.md'
        copia.parent.mkdir(parents=True);copia.write_text('# T-1\n')
        self.git('add','epic-x',repo=e['directory'])
        sha=self.commit(e)
        with self.assertRaisesRegex(ValueError,'copias de archivos de gestión'):dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'])
        self.git('rm','-rq','epic-x',repo=e['directory']);self.git('commit','-qm','sin copia',repo=e['directory'])
        sha=self.git('rev-parse','HEAD',repo=e['directory'])
        with self.assertRaisesRegex(ValueError,'falta el reporte'):dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'])
        untracked=Path(e['directory'])/'pendiente.txt';untracked.write_text('sin guardar')
        with self.assertRaises(ValueError) as todas:dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'],revisar=True)
        self.assertIn('sin commit',str(todas.exception));self.assertIn('falta el reporte',str(todas.exception))  # one round, every rule
        untracked.unlink()
        reporte=gestion/'epic-x/reports/T-1.md';reporte.parent.mkdir();reporte.write_text('SHA: ejemplo\n')
        with self.assertRaisesRegex(ValueError,'no cita el SHA'):dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'])
        (self.project/'resultado.txt').write_text('main avanzó\n')
        self.git('add','resultado.txt');self.git('commit','-qm','main toca lo mismo')
        reporte.write_text(f'SHA: {sha}\n')
        with self.assertRaisesRegex(ValueError,'Decisiones fuera del ticket'):dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'])
        reporte.write_text(f'SHA: {sha}\n## Decisiones fuera del ticket\nNinguna.\n')
        self.assertEqual(dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'],revisar=True)['status'],'listo-para-entregar')
        self.assertFalse(dw_nucleo.receipt(str(self.root),e['id']).exists())
        self.assertEqual(dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'])['commit'],sha)

    def test_reubicar_con_conflicto_lo_resuelve_el_pm_y_cierra_sin_rama_paralela(self):
        """Candado: dos entregas paralelas chocan; la segunda se reubica en su worktree administrado."""
        a=self.launch('T-1--PM-test--001');b=self.launch('T-2--PM-test--002')
        sha_a=self.commit(a,'versión A');self.deliver(a,sha_a);self.integrate(a);self.close(a)
        sha_b=self.commit(b,'versión B');dw_entrega.deliver(str(self.root),b['id'],sha_b,b['directory'])
        path=dw_nucleo.receipt(str(self.root),b['id'])
        with self.assertRaisesRegex(ValueError,'conflicto'):self.reubicar(b)
        pendiente=json.loads(path.read_text())
        self.assertEqual(pendiente['commit'],sha_b)
        self.assertEqual(pendiente['reubicando']['desde'],sha_b)
        with self.assertRaisesRegex(ValueError,'reubicar'):self.register_pr(b,sha_b)
        with self.assertRaisesRegex(ValueError,'conflictos sin resolver'):self.reubicar(b,'continuar')
        (Path(b['directory'])/'resultado.txt').write_text('versión A\nversión B\n')
        self.git('add','resultado.txt',repo=b['directory'])
        data=self.reubicar(b,'continuar')
        nuevo=self.git('rev-parse','HEAD',repo=b['directory'])
        self.assertNotEqual(nuevo,sha_b)
        self.assertEqual(data['commit'],nuevo)
        self.assertEqual(data['base'],b['base'])
        self.assertNotIn('reubicando',data)
        self.assertEqual(data['reubicada'],[{'desde':sha_b,'sobre':worktree_fixture.main_remoto(self.project)}])
        self.git('merge-base','--is-ancestor','main',nuevo)
        # MAIN-UNA-FUENTE: A ya integró en origin/main; el test de B es el mismo
        # y el diff contra esa base ya no agrega tests. El caso prueba reubicar.
        self.register_pr(b,nuevo,sin_rojo='reubicación sobre origin/main con el test ya integrado')
        dw_preview.register_preview(str(self.root),b['id'],1,None,None,None,None)
        self.integrate(b)
        self.assertEqual(self.close(b)['status'],'closed')
        self.assertFalse(Path(b['directory']).exists())

    def test_reubicar_sin_conflicto_y_abortar_restaura_la_entrega(self):
        a=self.launch('T-1--PM-test--001');b=self.launch('T-2--PM-test--002');c=self.launch('T-3--PM-test--003')
        sha_a=self.commit(a,'versión A');self.deliver(a,sha_a);self.integrate(a)
        path=Path(b['directory'])/'otro.txt';path.write_text('B\n')
        self.git('add','otro.txt',repo=b['directory']);self.git('commit','-qm','B',repo=b['directory'])
        sha_b=self.git('rev-parse','HEAD',repo=b['directory'])
        dw_entrega.deliver(str(self.root),b['id'],sha_b,b['directory'])
        data=self.reubicar(b)
        try:
            self.assertEqual(self.git('rev-parse','HEAD^2',repo=b['directory']),worktree_fixture.main_remoto(self.project))
        except subprocess.CalledProcessError:
            self.fail('sin segundo padre: reubicación sin fusión')
        self.assertEqual(data['reubicada'][0]['desde'],sha_b)
        self.assertEqual(self.reubicar(b),data)
        sha_c=self.commit(c,'versión C')
        dw_entrega.deliver(str(self.root),c['id'],sha_c,c['directory'])
        with self.assertRaisesRegex(ValueError,'conflicto'):self.reubicar(c)
        restaurado=self.reubicar(c,'abortar')
        self.assertEqual(self.git('rev-parse','HEAD',repo=c['directory']),sha_c)
        self.assertEqual(restaurado['commit'],sha_c)
        self.assertNotIn('reubicando',restaurado)

    @worktree_fixture.lento('crea worktrees, entrega y reubica con git real')
    def test_reubicar_usa_origin_main_aunque_el_main_local_este_atrasado(self):
        # REUBICAR-SOBRE-ORIGIN (M-5031): el main local del checkout compartido
        # nadie lo sincroniza; reubicar debe llevar la entrega a origin/main.
        a=self.launch('T-1--PM-test--001');b=self.launch('T-2--PM-test--002')
        atrasado=a['base']  # main al lanzar, antes de integrar A
        sha_a=self.commit(a,'versión A');self.deliver(a,sha_a);self.integrate(a)
        self.atrasar_main(atrasado)
        sha_b=self.commit_archivo(b,'otro.txt','B\n')
        dw_entrega.deliver(str(self.root),b['id'],sha_b,b['directory'])
        self.reubicar(b)
        try:
            self.assertEqual(self.rev('HEAD^2',entry=b),self.rev('refs/remotes/origin/main'))
        except subprocess.CalledProcessError:
            self.fail('sin segundo padre: reubicación sin fusión')

    def test_registrar_pr_avisa_al_po_una_vez_con_reporte_decisiones_y_que_mirar(self):
        tickets = self.root.parent / 'epic-x/tickets'; tickets.mkdir(parents=True)
        (tickets / 'T-1.md').write_text('ticket\n')
        e = self.launch(); sha = self.commit(e)
        reports = self.root.parent / 'epic-x/reports'; reports.mkdir()
        (reports / 'T-1.md').write_text(f'SHA {sha}\n## Decisiones fuera del ticket\n- jszip pasa a dependencia directa\n'
                                      f'## Qué mirar con sesión\n- el feed en /simulador\n## Logbook\n- x\n')
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        avisos = inbox.messages(str(self.root), 'PO')
        self.assertEqual(len(avisos), 1)
        texto = avisos[0].text
        for parte in ('PR #1', e['id'].split('--')[0],
                      'decisiones: - jszip pasa a dependencia directa', f'[pr:owner/app#1@{sha}]'):
            self.assertIn(parte, texto)
        # La ruta del reporte se acorta a su nombre solo si el aviso pasa el tope (depende de TMPDIR).
        self.assertRegex(texto, r'ver reporte (\S*/reports/)?T-1\.md ')
        self.assertLessEqual(len(texto), 300)
        self.assertNotIn('Qué mirar con sesión', texto)
        self.assertNotIn('Logbook', texto)
        self.assertTrue(pr_watch._already_delivered(self.root, f'[pr:owner/app#1@{sha}]'))
        self.register_pr(e, sha)
        self.assertEqual(len(inbox.messages(str(self.root), 'PO')), 1)

    def test_registrar_pr_incremental_compartidos_suite_completa(self):
        # Punto 6, candado 2: un diff que toca COMPARTIDOS corre suite completa.
        self._proyecto_descubrimiento()
        e = self.launch(); base = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], base, e['directory'])
        self.register_pr(e, base)
        compartido = Path(e['directory']) / 'scripts/verificar-commit.sh'
        head = self._corregir_en_rama(
            e, 'scripts/verificar-commit.sh',
            compartido.read_text(encoding='utf-8') + '# compartido tocado\n')
        with patch.object(dw_gate, '_gate_incremental',
                          side_effect=AssertionError('compartidos: suite completa')) as inc:
            self.register_pr(e, head)
        inc.assert_not_called()
        # REGISTRO-SIN-SUITE: el registro no deja fila de gate completa; la corre mergear.
        self.assertFalse((self.base / 'gate.log').exists())

    def test_legada_codex_dev_registra_cierra(self):
        """Candado 2026-11-27: codex/dev/ no es rama administrada; no se entrega."""
        e = self.launch_legacy()
        sha = self.commit(e)
        with self.assertRaisesRegex(ValueError, 'worktree administrado verificable'):
            dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.assertTrue(Path(e['directory']).exists())
        self.assertIn(e['branch'], self.git('branch', '--list'))
