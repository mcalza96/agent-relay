"""Split del fixture de dev_worktree: módulo nucleo. Tests movidos con texto idéntico."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw_fixture import (DevWorktreeFixture, DevWorktreeHelpers, HarnessEstadoFixture, Path, _BASE, _FIXTURE_TEMPS, _HUERFANOS_SIMULADOS, _PLANTILLA, _PLANTILLAS, _congelar_prefijo, _construir_base, _fixture_base, _junit_falso, _parchear, _restaurar_copia, dw, dw_cierre, dw_entrega, dw_gate, dw_lineas, dw_nucleo, dw_preview, dw_registro, gate_cola, harness, inbox, install, integracion, json, os, patch, pr_watch, repo_base, salta_en_rapido, shutil, subprocess, sys, tempfile, unittest, wake_nucleo, worktree_fixture)  # noqa: F401 -- dobles y fixtures en una sola copia
from worktree import state as dw_nucleo  # noqa: F401 -- ancla de la selección incremental

@salta_en_rapido
class DevWorktreeNucleoTest(DevWorktreeFixture, DevWorktreeHelpers, unittest.TestCase):
    def test_crea_desde_main_bloquea_y_recupera_mismo_pedido(self):
        e=self.launch()
        self.assertEqual(dw_nucleo.metadata(e['directory'])['gestion'],str(self.root.parent))
        self.assertEqual(self.git('rev-parse','HEAD',repo=e['directory']),self.git('rev-parse','main'))
        self.assertIn('locked',self.git('worktree','list','--porcelain'))
        self.assertEqual(dw_entrega.prepare(str(self.root),e),dw_nucleo.metadata(e['directory']))
        self.assertFalse((Path(e['directory'])/'scrum-dev.json').exists())
        other=self.launch('T-1--PM-test--002')
        self.assertNotEqual(e['directory'],other['directory'])
        self.assertNotEqual(e['branch'],other['branch'])
        self.assertEqual(self.git('status','--porcelain',repo=e['directory']),'')

    def test_preparacion_rechaza_plugin_no_commiteado(self):
        path=self.project/'.opencode/plugin/guard.js'
        self.git('rm','.opencode/plugin/guard.js')
        self.git('commit','-qm','Fixture sin plugin')
        self.git('push','-q','origin','main')  # la base es origin/main: ahí falta el plugin
        path.write_text(install.entries()['.opencode/plugin/guard.js'])
        with self.assertRaises(ValueError):self.launch()
        self.assertNotIn('dev/',self.git('branch','--list'))

    def test_sin_entrega_o_integracion_no_se_retira(self):
        e=self.launch();sha=self.commit(e)
        with self.assertRaisesRegex(ValueError,'falta una entrega'):self.close(e)
        self.deliver(e,sha)
        with self.assertRaisesRegex(ValueError,'no está integrado'):self.close(e)
        self.assertTrue(Path(e['directory']).exists())
        # REGISTRO-SIN-SUITE: registrar-pr no corre gate; cerrar falló antes del gate.
        self.assertFalse((self.base/'gate.log').exists())

    def test_verde_retira_solo_despues_de_integrar_y_verificar_sha(self):
        e, sha=self.prefijo_registrado();self.integrate(e)
        result=self.close(e)
        self.assertEqual(result['status'],'closed')
        self.assertEqual(result['verified'],sha)
        self.assertFalse((self.base/'gate.log').exists())  # cerrar no corre suite
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'],self.git('branch','--list'))
        self.assertEqual(result,self.close(e))
        self.assertFalse((self.base/'gate.log').exists())
        self.assertEqual(result['despliegue']['estado'],'sin_estado')

    def test_cierre_registra_integrado_sin_desplegar_por_cupo(self):
        # Candado 2026-11-10: Vercel rechazó #84/#85/#81 por cupo y el cierre no lo vio.
        e, sha=self.prefijo_registrado();self.integrate(e)
        self.statuses=[{'context':'Vercel','state':'failure',
                        'description':'Deployment rate limited — retry in 24 hours.'}]
        result=self.close(e)
        self.assertEqual(result['status'],'closed')
        self.assertEqual(result['despliegue']['estado'],'bloqueado_cupo')
        guardado=json.loads(dw_nucleo.receipt(str(self.root),e['id']).read_text())
        self.assertEqual(guardado['despliegue']['estado'],'bloqueado_cupo')

    def test_runtime_desconocido_o_timestamps_iguales_no_autorizan_retiro(self):
        e, sha=self.prefijo_registrado();self.integrate(e)
        # R4 (M-1043): sesión borrada SIN recibo `delivered`; la regla global no aplica.
        recibo=dw_nucleo.receipt(str(self.root),e['id'])
        datos=json.loads(recibo.read_text())
        datos['status']='lanzado'
        recibo.write_text(json.dumps(datos)+'\n')
        self.harness_estado.estados.pop(e['session'])
        with self.assertRaisesRegex(ValueError,'idle'):self.close(e)
        with self.assertRaisesRegex(ValueError,'idle'):self.close(e)
        self.assertTrue(Path(e['directory']).exists())
        # REGISTRO-SIN-SUITE: registrar-pr no corre gate; cerrar falló en idle, antes del gate.
        self.assertFalse((self.base/'gate.log').exists())

    def test_sesion_borrada_por_el_reap_no_bloquea_el_cierre(self):
        e, sha=self.prefijo_registrado();self.integrate(e)
        self.harness_estado.estados.pop(e['session'])
        (self.root/'.lanzar'/'.aviso-dev').write_text(e['session']+'\n')
        self.close(e)
        self.assertFalse(Path(e['directory']).exists())

    def test_cherry_pick_integrado_es_valido(self):
        e, sha=self.prefijo_registrado()
        (self.project/'otro.txt').write_text('otra entrega')
        self.git('add','otro.txt');self.git('commit','-qm','Otro commit en main')
        self.git('cherry-pick',sha)
        integrated=self.git('rev-parse','main')
        worktree_fixture.integrar_en_remoto(self.project, integrated, main_local=integrated)
        self.assertNotEqual(integrated,sha)
        self.assertEqual(self.close(e)['verified'],integrated)

    def test_reubicar_exige_dev_terminado(self):
        a, _ = self.prefijo_entregado()
        # R4 (M-1043): HEAD movido del commit entregado; la regla global no aplica.
        self.avanzar_worktree(a)
        self.harness_estado.estados[a['session']] = 'ocupada'
        with self.assertRaisesRegex(ValueError,'idle'):self.reubicar(a)

    @worktree_fixture.lento('git real: integra en el bare y comprueba los dos refs')
    def test_integrate_deja_el_main_local_atrasado_y_cierra_desde_origin(self):
        """MAIN-UNA-FUENTE: si el fixture igualara los dos refs, este test no vería nada."""
        e, sha = self.prefijo_registrado()
        self.integrate(e)
        local = self.main_local()
        remoto = self.main_remoto()
        self.assertNotEqual(local, remoto)
        self.assertEqual(self.close(e)['verified'], remoto)

    def test_sin_registro_de_preview_cierra_si_esta_en_main(self):
        # Ampliación 2: sin sellos de pr/preview pero con el commit en main,
        # cerrar retira igual y lo registra como integracion-en-main.
        e, sha = self.prefijo_entregado()
        self.integrate(e)
        result=self.close(e)
        self.assertEqual(result['status'],'closed')
        self.assertEqual(result['cerrado-por'],f"integracion-en-main {self.git('rev-parse','refs/remotes/origin/main')}")
        self.assertFalse(Path(e['directory']).exists())

    def test_sin_registro_de_preview_fuera_de_main_rechaza(self):
        e, sha = self.prefijo_entregado()
        with self.assertRaisesRegex(ValueError,'falta registrar preview'):self.close(e)
        self.assertTrue(Path(e['directory']).exists())

    def test_preview_que_no_termina_conserva_entrega(self):
        e, sha=self.prefijo_registrado();self.integrate(e)
        path=dw_nucleo.receipt(str(self.root),e['id']);data=json.loads(path.read_text())
        data['preview']={'pid':123,'port':3106,'cwd':e['directory'],'started':'original','sha':sha}
        path.write_text(json.dumps(data))
        with patch("worktree.preview_process.stop",side_effect=ValueError('preview aún activo')):
            with self.assertRaisesRegex(ValueError,'preview aún activo'):self.close(e)
        self.assertTrue(Path(e['directory']).exists())
        self.assertEqual(json.loads(path.read_text())['status'],'delivered')

    def test_comando_contiene_root_e_id_reales(self):
        import shlex
        command=shlex.split(dw_nucleo.close_command(str(self.root),'T-1','a'*40))
        self.assertEqual(command[3],str(self.root))
        self.assertIn('--sincronizar',command)

    def test_sync_avanza_checkout_limpio_y_respeta_el_sucio(self):
        e=self.launch();sha=self.commit(e)
        with patch.object(dw_nucleo, 'git',wraps=dw_nucleo.git) as run:
            def call(repo,*args):
                if args==('fetch','origin','main'):return ''
                if args==('rev-parse','refs/remotes/origin/main'):return sha
                return dw_nucleo.git_original(repo,*args)
            dw_nucleo.git_original=run._mock_wraps
            run.side_effect=call
            # Cambio CON seguimiento sin commitear: sí bloquea (candado real).
            (self.project/'.gitignore').write_text('node_modules/\ncambio sin commitear/\n')
            with self.assertRaisesRegex(ValueError,'main está en uso por un checkout con cambios'):dw_nucleo.sync_main(str(self.project),sha)
            self.assertEqual(self.git('rev-parse','main'),e['base'])
            self.git('checkout','--','.gitignore')
            # Archivo SIN seguimiento: ya no bloquea, main avanza en el mismo checkout.
            (self.project/'sucio.txt').write_text('sin guardar')
            dw_nucleo.sync_main(str(self.project),sha)
            self.assertEqual((self.project/'sucio.txt').read_text(),'sin guardar')
        self.assertEqual(self.git('rev-parse','main'),sha)
        self.assertEqual(self.git('status','--porcelain'),'?? sucio.txt')
        (self.project/'sucio.txt').unlink()
        self.assertEqual(self.git('status','--porcelain'),'')

    def test_registrar_pr_reemplaza_pr_viejo_cerrado_sin_mergear(self):
        # EJEC-RP: CLOSED y no mergeado → reemplaza y deja pr_reemplazado=1.
        e, sha2 = self._entrega_con_pr1()
        prs = {1: {'state': 'closed', 'merged': False, 'merged_at': None, 'head': 'b' * 40, 'branch': e['branch']},
               2: {'state': 'open', 'head': sha2, 'branch': e['branch']}}
        with self._gh_con_prs(prs):
            result = self.register_pr(e, sha2, pr=2)
        self.assertEqual((result['pr'], result['pr_reemplazado'], result['pr_head']), (2, 1, sha2))
        recibo = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertEqual((recibo['pr'], recibo['pr_reemplazado']), (2, 1))

    def test_registrar_pr_rechaza_reemplazo_si_el_viejo_sigue_abierto(self):
        # EJEC-RP: viejo abierto → rechaza con `cierra el PR #1 primero`, sin tocar el recibo.
        e, sha2 = self._entrega_con_pr1()
        prs = {1: {'state': 'open', 'head': 'b' * 40, 'branch': e['branch']},
               2: {'state': 'open', 'head': sha2, 'branch': e['branch']}}
        path = dw_nucleo.receipt(str(self.root), e['id']); before = path.read_bytes()
        with self._gh_con_prs(prs):
            with self.assertRaisesRegex(ValueError, r'cierra el PR #1 primero'):
                dw_registro.register_pr(str(self.root), e['id'], 2, sha2)
        self.assertEqual(path.read_bytes(), before)

    def test_registrar_pr_rechaza_reemplazo_si_el_viejo_esta_mergeado(self):
        # EJEC-RP: viejo CLOSED y mergeado → rechaza con `cierra el PR #1 primero`, sin tocar el recibo.
        e, sha2 = self._entrega_con_pr1()
        prs = {1: {'state': 'closed', 'merged': True, 'merged_at': '2026-11-18T10:00:00Z',
                   'head': 'b' * 40, 'branch': e['branch']},
               2: {'state': 'open', 'head': sha2, 'branch': e['branch']}}
        path = dw_nucleo.receipt(str(self.root), e['id']); before = path.read_bytes()
        with self._gh_con_prs(prs):
            with self.assertRaisesRegex(ValueError, r'cierra el PR #1 primero'):
                dw_registro.register_pr(str(self.root), e['id'], 2, sha2)
        self.assertEqual(path.read_bytes(), before)

    def test_registrar_pr_head_atrasado_limpio_se_registra_tal_cual(self):
        # SYNC-SOLO-CONFLICTO (reemplaza el rechazo del punto 4): main avanzó
        # sin conflicto → el pedido suelto se registra con su head, sin reubicar.
        e, sha = self.prefijo_entregado()
        self.register_pr(e, sha)
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        sha2 = self.commit(e, 'segunda')
        self.assertEqual(self.register_pr(e, sha2)['pr_head'], sha2)
        self.assertNotEqual(self.git('merge-base', 'origin/main', sha2), self.git('rev-parse', 'origin/main'))

    def test_entrega_selectiva_corre_solo_afectados(self):
        # GATE-DOS-NIVELES: la entrega corre solo los tests que importan lo
        # cambiado (test_foo, no test_otro, sin discover); la fila dice modo
        # incremental con los módulos.
        self._proyecto_descubrimiento()
        e = self.launch()
        sha = self._corregir_en_rama(e, 'scripts/prod_foo.py', 'VALOR = 1\nOTRO = 2\n')
        comandos = self._entregar_espiando(e, sha)
        self.assertTrue(comandos)
        for c in comandos:
            self.assertNotIn('discover', c)
        self.assertTrue(any('test_foo' in c for c in comandos))
        self.assertFalse(any('test_otro' in c for c in comandos))
        inc = [f for f in self._filas_gate()
               if f.get('sha') == sha and f.get('etapa') == 'incremental']
        self.assertEqual(len(inc), 1)
        self.assertEqual((inc[0]['resultado'], inc[0]['modo'], inc[0]['modulos']),
                         ('ok-incremental', 'incremental', ['test_foo']))

    def test_fallido_no_deja_procesos_con_cwd_en_el_temporal(self):
        """TEST-PREVIEW-HUERFANO: un test que falla con el servidor arriba no deja huérfanos.

        Corre por dentro un test que falla sin bajar su servidor y exige 0
        procesos con cwd en el temporal después: el cleanup registrado donde
        nace el servidor los termina, pase o falle el test.
        """
        interior = DevWorktreeTest('auxiliar_servidor_arriba_y_falla')
        resultado = unittest.TestResult()
        interior.run(resultado)
        try:
            self.assertEqual(len(resultado.failures), 1, 'el interior debe fallar a propósito')
            self.assertEqual(wake_nucleo.procesos_en_worktree(str(self.base)), [])
        finally:
            wake_nucleo.terminar_procesos_worktree(str(self.base))

    def test_preview_con_commit_unico_no_se_retira(self):
        e, sha=self.prefijo_registrado();self.integrate(e)
        extra=self.base/'preview';self.git('worktree','add','--detach',str(extra),sha)
        (extra/'unico.txt').write_text('no integrado')
        self.git('add','unico.txt',repo=extra);self.git('commit','-qm','Preview único',repo=extra)
        unique=self.git('rev-parse','HEAD',repo=extra)
        path=dw_nucleo.receipt(str(self.root),e['id']);data=json.loads(path.read_text())
        data['preview']={'pid':123,'started':'original','cwd':str(extra),'port':3106,'sha':unique}
        path.write_text(json.dumps(data))
        with patch("worktree.preview_process.stop") as stop:
            with self.assertRaisesRegex(ValueError,'no está integrado'):self.close(e)
            stop.assert_not_called()
        self.assertTrue(extra.exists())
        self.assertTrue(Path(e['directory']).exists())

    def test_recibo_closed_reverifica_preview(self):
        e, sha=self.prefijo_registrado();self.integrate(e)
        self.close(e)
        path=dw_nucleo.receipt(str(self.root),e['id']);data=json.loads(path.read_text())
        data['preview']={'pid':123};path.write_text(json.dumps(data))
        with patch("worktree.preview_process.stop",side_effect=ValueError('preview aún activo')) as stop:
            with self.assertRaisesRegex(ValueError,'preview aún activo'):self.close(e)
            stop.assert_called_once_with(data['preview'])

    def test_sync_main_sin_cambiar_checkout_ni_indice_compartido(self):
        e=self.launch();sha=self.commit(e)
        self.git('switch','-c','shared')
        (self.project/'ajeno.txt').write_text('edición de otro actor')
        self.git('add','ajeno.txt')
        before=self.git('diff','--cached')
        self.git('update-ref','refs/remotes/origin/main',sha)
        original=dw_nucleo.git
        def call(repo,*args):
            if args==('fetch','origin','main'):return ''
            return original(repo,*args)
        with patch.object(dw_nucleo, 'git',side_effect=call):dw_nucleo.sync_main(str(self.project),sha)
        self.assertEqual(self.git('rev-parse','main'),sha)
        self.assertEqual(self.git('rev-parse','HEAD'),e['base'])
        self.assertEqual(self.git('diff','--cached'),before)
        self.assertEqual((self.project/'ajeno.txt').read_text(),'edición de otro actor')

    def test_sync_divergencia_explica_bloqueo_sin_reemplazar_historia(self):
        e=self.launch();sha=self.commit(e)
        (self.project/'local.txt').write_text('commit local exclusivo')
        self.git('add','local.txt');self.git('commit','-qm','Historia local')
        old=self.git('rev-parse','main')
        self.git('update-ref','refs/remotes/origin/main',sha)
        original=dw_nucleo.git
        def call(repo,*args):
            if args==('fetch','origin','main'):return ''
            return original(repo,*args)
        with patch.object(dw_nucleo, 'git',side_effect=call):
            with self.assertRaisesRegex(ValueError,'main local diverge'):dw_nucleo.sync_main(str(self.project),sha)
        self.assertEqual(self.git('rev-parse','main'),old)
        self.assertEqual(self.git('rev-parse','HEAD'),old)

    def test_pedido_y_linea_nacen_de_origin_main_aunque_main_local_este_atrasado(self):
        # Costos 2026-11-17: los worktrees nacieron sobre c308302 con main ya en 3d5dd08.
        local = self.git('rev-parse', 'main')
        otro = self.base / 'otro'
        subprocess.run(['git', 'clone', '-q', str(self.base / 'origin.git'), str(otro)], check=True)
        (otro / 'nuevo.txt').write_text('avance de otro PM\n')
        for args in (['add', 'nuevo.txt'], ['-c', 'user.name=x', '-c', 'user.email=x@x', 'commit', '-qm', 'avance'],
                     ['push', '-q', 'origin', 'main']):
            subprocess.run(['git', '-C', str(otro), *args], check=True)
        remoto = self.git('rev-parse', 'HEAD', repo=str(otro))
        self.assertEqual(self.launch()['base'], remoto)
        self.assertEqual(self.abrir_linea()['base'], remoto)
        self.assertEqual(self.git('rev-parse', 'main'), local)  # main local no se toca

    def test_reubicar_con_linea_rechaza_y_deriva_a_integrar(self):
        """Candado línea obligatoria: un pedido de línea no se reubica; se integra y sincroniza."""
        _, e, _ = self.prefijo_linea('repost', 'T-1--PM-test--001', 'T-1--PM-test--001', integrar=False)
        with self.assertRaisesRegex(ValueError, r'integrar.*linea sincronizar'):
            self.reubicar(e)

    def test_lanzar_con_linea_valida_dueno_y_la_guarda(self):
        import messaging.mailbox as inbox
        prompt = self.base/'prompt.md'; prompt.write_text('TO: dev T-1\nhaz T-1\n')
        with self.assertRaisesRegex(ValueError, 'no existe'):
            inbox.lanzar(str(self.root), 'PM-test', 'T-1', str(prompt), project=str(self.project), linea='repost')
        self.abrir_linea()
        with self.assertRaisesRegex(ValueError, 'es de PM-test'):
            inbox.lanzar(str(self.root), 'PM-otro', 'T-1', str(prompt), project=str(self.project), linea='repost')
        uniq = inbox.lanzar(str(self.root), 'PM-test', 'T-1', str(prompt), project=str(self.project), linea='repost')
        self.assertEqual(json.loads((self.root/'.lanzar'/f'{uniq}.json').read_text())['linea'], 'repost')

    def test_entrega_nueva_usa_rama_dev(self):
        # Dueño 2026-11-11: Codex fuera de la skill; las entregas nuevas usan dev/<pedido>.
        e = self.launch()
        self.assertEqual(e['branch'], f"dev/{e['id']}")
        self.assertNotIn('codex', e['branch'])

    def test_aislamiento_entre_copias_en_orden_inverso(self):
        import io
        # Dos tests que mutan la copia (archivo nuevo + commit) corridos en orden
        # inverso: cada setUp restaura la plantilla, así que el segundo no ve lo
        # que dejó el primero. Si la copia se compartiera, MutaA fallaría.
        base_inicial = self.git('rev-parse', 'main')

        class Mutar(unittest.TestCase):
            # Misma marca de integración que el resto del módulo: estos dobles
            # anidados lanzan git real, no son unitarios.
            _integracion = True
            setUp = DevWorktreeFixture.setUp
            tearDown = DevWorktreeFixture.tearDown
            git = DevWorktreeFixture.git
            gh = DevWorktreeFixture.gh

            def mutar(self, marca, ajena):
                self.assertFalse((self.project / ajena).exists())
                self.assertEqual(self.git('rev-parse', 'main'), base_inicial)
                (self.project / marca).write_text(marca + '\n')
                self.git('add', marca)
                self.git('commit', '-qm', marca)
                self.assertTrue((self.project / marca).exists())
                return self.git('rev-parse', 'main')

        class MutaA(Mutar):
            def test_muta(self):
                self.assertNotEqual(self.mutar('marca-A', 'marca-B'), base_inicial)

        class MutaB(Mutar):
            def test_muta(self):
                self.assertNotEqual(self.mutar('marca-B', 'marca-A'), base_inicial)

        corridas = unittest.TestSuite([MutaB('test_muta'), MutaA('test_muta')])
        salida = io.StringIO()
        resultado = unittest.TextTestRunner(stream=salida, verbosity=0).run(corridas)
        self.assertTrue(resultado.wasSuccessful(), salida.getvalue())
        self.assertEqual(resultado.testsRun, 2)

@integracion
class GitMemoTest(unittest.TestCase):
    """QTEST-6 paso 8: las consultas fijas no relanzan git; HEAD y las ramas siempre se preguntan."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.repo = self.temp.name
        for args in (['init', '-qb', 'main'], ['-c', 'user.name=F', '-c', 'user.email=f@x.invalid',
                                                'commit', '-q', '--allow-empty', '-m', 'base']):
            subprocess.run(['git', '-C', self.repo, *args], check=True, capture_output=True)
        self.sha = dw_nucleo.git(self.repo, 'rev-parse', 'HEAD')

    def tearDown(self):
        self.temp.cleanup()

    def _llamadas(self, *args):
        real = subprocess.run
        with patch.object(subprocess, 'run', side_effect=real) as corre:
            for _ in range(3):
                dw_nucleo.git(self.repo, *args)
        return corre.call_count

    def test_sha_completo_y_raiz_se_preguntan_una_vez(self):
        self.assertLessEqual(self._llamadas('rev-parse', self.sha), 1)
        self.assertLessEqual(self._llamadas('rev-parse', '--show-toplevel'), 1)

    def test_head_se_pregunta_siempre(self):
        self.assertEqual(self._llamadas('rev-parse', 'HEAD'), 3)

    def test_sha_inexistente_no_se_recuerda(self):
        falso = '0' * 40
        for _ in range(2):
            with self.assertRaises(ValueError):
                dw_nucleo.git(self.repo, 'rev-parse', '--verify', falso + '^{commit}')
            with self.assertRaises(ValueError):
                dw_nucleo.git(self.repo, 'rev-parse', falso + '^{commit}')

    def test_archivo_en_commit_fijo_se_lee_una_vez(self):
        Path(self.repo, 'a.txt').write_text('x')
        subprocess.run(['git', '-C', self.repo, 'add', 'a.txt'], check=True)
        subprocess.run(['git', '-C', self.repo, '-c', 'user.name=F', '-c', 'user.email=f@x.invalid',
                        'commit', '-qm', 'a'], check=True)
        sha = subprocess.run(['git', '-C', self.repo, 'rev-parse', 'HEAD'], capture_output=True,
                             text=True, check=True).stdout.strip()
        self.assertLessEqual(self._llamadas('show', f'{sha}:a.txt'), 1)
        self.assertEqual(self._llamadas('show', 'HEAD:a.txt'), 3)

# El test de huérfanos instancia su propia clase por su nombre histórico.
# Es una función (no un alias de clase) para que discovery no la cuente dos veces.
def DevWorktreeTest(nombre):
    return DevWorktreeNucleoTest(nombre)
