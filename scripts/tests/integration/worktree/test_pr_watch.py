"""PRs del remoto alimentan el mismo buzón que ya despierta al PO."""
import datetime
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from integracion import salta_en_rapido
from worktree_fixture import lento  # noqa: E402
from unittest.mock import patch

import messaging.mailbox as inbox
import worktree.deploy as despliegue
import launcher.launch as lanzar
import worktree.engine as motor
import worktree.pr_watch as pr_watch
import core.thresholds as umbrales
from worktree import close as dw_cierre; from worktree import state as nucleo
from config_fixture import config_local  # CONFIG-FIXTURES: helper único


def _proceso(*args, **kwargs):
    """T1: el subproceso lo lanza el helper, no el cuerpo del test."""
    return subprocess.run(*args, **kwargs)


def pull(number=1, sha='a'*40, **values):
    item={'number':number,'state':'open','draft':False,'title':'Cambio visible',
          'base':{'ref':'main','repo':{'full_name':'owner/app'}},
          'head':{'sha':sha},'html_url':f'https://github.com/owner/app/pull/{number}'}
    item.update(values)
    return item


@salta_en_rapido
@lento('git remote y buzón reales con worktrees del fixture')
class PRWatchTest(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.base=Path(self.temp.name)
        self.repo=self.base/'app';self.repo.mkdir()
        self.root=self.base/'gestion/inbox';self.root.mkdir(parents=True)
        subprocess.run(['git','init','-q',str(self.repo)],check=True)
        subprocess.run(['git','-C',str(self.repo),'remote','add','origin','https://github.com/owner/app.git'],check=True)
        config_local(self.repo).write_text('gestion = "../gestion"\n')
        self.pages=[[pull()]]
        self.calls=[]
        self.mock=patch.object(pr_watch,'_gh',side_effect=self.gh)
        self.mock.start()

    def tearDown(self):
        self.mock.stop();self.temp.cleanup()

    def gh(self, repo, *args):
        self.calls.append((repo,args))
        if args[0]=='repo':return 'owner/app\n'
        self.assertEqual(args[:3],('api','--paginate','--slurp'))
        self.assertIn('state=open&base=main&per_page=100',args[3])
        return json.dumps(self.pages)

    def scan(self):return pr_watch.scan(str(self.repo))
    def messages(self):return inbox.messages(str(self.root),'PO')

    def test_avisa_todas_las_paginas_solo_abiertos_listos_para_main(self):
        self.pages=[[pull(),pull(2,draft=True),pull(3,state='closed')],
                    [pull(4,base={'ref':'dev'}),pull(5)]]
        result=self.scan()
        self.assertEqual(len(result),2)
        messages=self.messages()
        self.assertEqual(len(messages),2)
        self.assertIn('https://github.com/owner/app/pull/1',messages[0].text)
        self.assertIn('HEAD '+'a'*40,messages[0].text)
        self.assertIn('no autoriza el merge',messages[0].text)
        self.assertIn('pull/5',messages[1].text)
        self.assertEqual(self.calls[0][0],str(self.repo))

    def test_repetir_no_duplica_pero_head_nuevo_despierta_otra_vez(self):
        self.scan();self.assertEqual(self.scan(),[])
        self.pages=[[pull(sha='b'*40)]]
        self.scan()
        self.assertEqual(len(self.messages()),2)
        self.assertIn('b'*40,self.messages()[-1].text)

    @lento('git real: el fixture crea el repo y la lectura de buzones usa el token del head')
    def test_head_avisado_por_registrar_pr_no_duplica(self):
        # AVISO-ACCIONABLE: registrar-pr avisa a las firmas (claude cuando la
        # política no incluye al PO); pr-watch no retransmite el mismo token.
        token=f'[pr:owner/app#1@{"a"*40}]'
        inbox.send(str(self.root),'claude','registrar-pr',f'[encargo] PR listo {token}',
                   clase='firma')
        resultado=self.scan()
        self.assertTrue(any('sin duplicar' in linea for linea in resultado),resultado)
        self.assertEqual(self.messages(),[])
        self.pages=[[pull(sha='b'*40)]]
        self.scan()  # rescate: head sin registrar-pr sí avisa al PO
        self.assertEqual(len(self.messages()),1)
        self.assertIn('b'*40,self.messages()[0].text)

    def test_concurrencia_solo_entrega_un_aviso(self):
        results=[]
        threads=[threading.Thread(target=lambda:results.append(self.scan())) for _ in range(3)]
        for thread in threads:thread.start()
        for thread in threads:thread.join()
        self.assertEqual(len(self.messages()),1)
        self.assertEqual(sum('PO avisado' in line for result in results for line in result),1)

    def test_fallo_envio_no_marca_y_el_siguiente_barrido_reintenta(self):
        with patch.object(inbox,'send',side_effect=OSError('disco lleno')):
            self.assertIn('disco lleno',self.scan()[0])
        self.assertFalse((self.root/'.pr-watch.json').exists())
        self.scan();self.assertEqual(len(self.messages()),1)

    def test_api_fallida_no_parece_cero_prs_ni_bloquea_reintento(self):
        with patch.object(pr_watch,'_gh',side_effect=ValueError('GitHub 503')):
            self.assertIn('GitHub 503',self.scan()[0])
        self.assertFalse((self.root/'.pr-watch.json').exists())
        self.scan();self.assertEqual(len(self.messages()),1)

    def test_recupera_envio_si_cae_antes_de_persistir_estado(self):
        with patch.object(inbox,'write_request',side_effect=OSError('fallo posterior')):
            self.assertIn('fallo posterior',self.scan()[0])
        self.assertEqual(len(self.messages()),1)
        self.assertIn('recuperado',self.scan()[0])
        self.assertEqual(len(self.messages()),1)
        self.assertEqual(self.scan(),[])

    def test_recupera_envio_ya_archivado_sin_duplicar(self):
        with patch.object(inbox,'write_request',side_effect=OSError('fallo posterior')):self.scan()
        archive=self.root/'archivo';archive.mkdir()
        (self.root/'PO.md').rename(archive/'PO-2026-11.md')
        self.assertIn('recuperado',self.scan()[0])
        self.assertEqual(self.messages(),[])
        self.assertEqual(self.scan(),[])

    def test_rechaza_repo_ajeno_y_shape_invalido_sin_marcar(self):
        for bad in [pull(base={'ref':'main','repo':{'full_name':'other/app'}}),
                    pull(head={'sha':'no-sha'}),pull(number=True),pull(html_url='https://github.com/other/app/pull/1')]:
            with self.subTest(pr=bad):
                self.pages=[[bad]]
                self.assertIn('falló',self.scan()[0])
                self.assertEqual(self.messages(),[])
                self.assertFalse((self.root/'.pr-watch.json').exists())
        self.pages={'not':'pages'}
        self.assertIn('paginada inválida',self.scan()[0])

    def test_sin_remote_no_consulta_red_y_sin_buzon_no_lo_recrea(self):
        _proceso(['git','-C',str(self.repo),'remote','remove','origin'],check=True)
        self.assertEqual(self.scan(),[]);self.assertEqual(self.calls,[])
        self.root.rmdir()
        self.assertIn('buzón ausente',self.scan()[0])
        self.assertFalse(self.root.exists())

    def test_repo_de_gh_debe_corresponder_a_origin_y_soporta_ssh(self):
        self.assertEqual(pr_watch._origin_name('git@github.com:owner/app.git'),'owner/app')
        self.assertEqual(pr_watch._origin_name('ssh://git@github.com/owner/app.git'),'owner/app')
        with patch.object(pr_watch,'_gh',return_value='other/app'):
            self.assertIn('distinto de origin',self.scan()[0])
        self.assertEqual(self.messages(),[])

    def test_estado_corrupto_se_preserva_no_reenvia_a_ciegas(self):
        state=self.root/'.pr-watch.json';state.write_text('{not-json')
        self.assertIn('falló',self.scan()[0])
        self.assertEqual(state.read_text(),'{not-json')
        self.assertEqual(self.messages(),[])


@salta_en_rapido
@lento('git real del fixture con PRs, avisos y cierre de worktrees')
class ClosureWatchTest(unittest.TestCase):
    tearDown = PRWatchTest.tearDown
    messages = PRWatchTest.messages

    def avisos_linea(self):
        # AVISOS-SOLO-CON-ACCION: el "sin merge" también va al PM; aquí solo
        # cuentan los avisos de línea quieta que candea este test.
        return [m for m in inbox.messages(str(self.root), 'PM-urgencias')
                if '[linea-quieta:' in m.text]

    def scan(self):
        """Pasada completa: pr-watch solo avisa; el cierre lo hace el motor."""
        resultado = PRWatchTest.scan(self)
        # El recibo trae la hora del merge: la gracia se decide con ese dato.
        self.delivery['merged_at'] = self.closed.get('merged_at')
        self.save()
        motor.avanzar(str(self.root))
        return resultado
    def setUp(self):
        PRWatchTest.setUp(self)
        self.pages=[]
        self.closed=pull(state='closed', merged_at='2026-11-06T22:16:28Z',
                         head={'sha':'b'*40,'ref':'codex/dev/SIM-185--001'})
        self.delivery={'id':'SIM-185--001','project':str(self.repo),
                       'branch':'codex/dev/SIM-185--001','status':'delivered','pr':1,
                       'pr_head':'b'*40,'commit':'a'*40}
        self.path=self.root/'.lanzar/SIM-185--001.delivery'
        self.path.parent.mkdir()
        self.save()
        # El motor no consulta gh: la ascendencia la decide el doble del PR.
        self.en_main = set()
        self.entrada = {'id': self.delivery['id'], 'project': str(self.repo),
                        'ticket': 'SIM', 'pm': 'PM-x', 'session': 'ses-' + self.delivery['id'],
                        'branch': self.delivery['branch'], 'base': 'd'*40,
                        'gestion': str(self.root.parent),
                        'directory': str(self.base / 'wt' / self.delivery['id'])}
        self.delivery.update({k: self.entrada[k] for k in
                              ('id', 'project', 'branch', 'base', 'gestion', 'directory', 'session')})
        self.save()
        def ancestor(project, older, newer):
            if older in self.en_main:
                return True
            fusionado = (self.closed.get('state') == 'closed' and self.closed.get('merged_at')
                         and not pr_watch._reciente(self.closed['merged_at']))
            puntas = {self.closed.get('head', {}).get('sha'),
                      self.delivery.get('pr_head'), self.delivery.get('commit')}
            return fusionado and older in puntas
        for objetivo, valor in (
                (patch.object(nucleo, '_entry', return_value=self.entrada), None),
                (patch.object(nucleo, '_commit', side_effect=lambda repo, valor: valor), None),
                (patch.object(nucleo, '_ancestor', side_effect=ancestor), None),
                (patch.object(dw_cierre, '_entry', return_value=self.entrada), None),
                (patch.object(dw_cierre, '_idle', return_value=None), None),
                (patch.object(dw_cierre, '_commit', side_effect=lambda repo, valor: valor), None),
                (patch.object(dw_cierre, 'git',
                              side_effect=lambda repo, *args: 'b'*40 if args[0] == 'rev-parse' else ''), None),
                (patch.object(dw_cierre, '_ancestor', side_effect=ancestor), None),
                (patch.object(dw_cierre, '_integrated', return_value=None), None),
                (patch.object(despliegue, 'estado', return_value={'estado':'sin_estado'}), None),
                (patch.object(despliegue, 'aviso', return_value=''), None),
                (patch("worktree.engine_integrate.aplica", return_value=False), None)):
            objetivo.start()
            self.addCleanup(objetivo.stop)
        # PEDIDO-SIN-RECIBO: los lanzamientos de este fixture son devs vivos
        # según el cupo (doble del puerto), para que `lineas_quietas` siga
        # eximiendo la línea por el dev busy de `lanzamiento`.
        doble=SimpleNamespace(activas=lambda _root, entradas: list(entradas))
        parche=patch.object(lanzar, '_puerto', return_value=doble)
        parche.start()
        self.addCleanup(parche.stop)

    def save(self):self.path.write_text(json.dumps(self.delivery))

    def gh(self, repo, *args):
        if args[0]=='api' and args[-1].startswith('repos/owner/app/pulls/1'):
            self.calls.append((repo,args));return json.dumps(self.closed)
        if args[0]=='api' and 'state=closed' in args[-1]:
            self.calls.append((repo,args));return json.dumps([[self.closed]])
        return PRWatchTest.gh(self,repo,*args)

    def test_avisa_merge_pendiente_una_vez_con_comando_y_no_borra(self):
        # Antes: aviso de cierre pendiente al PO. Ahora: motor cierra por la
        # primitiva, sin avisos ni escritura manual del status.
        self.assertEqual(self.scan(),[])
        self.assertEqual(self.messages(),[])
        self.assertEqual(json.loads(self.path.read_text())['status'],'closed')
        self.scan()
        self.assertEqual(self.messages(),[])
        self.assertEqual(json.loads(self.path.read_text())['status'],'closed')

    def test_merge_reciente_no_es_cierre_pendiente(self):
        from datetime import datetime, timedelta, timezone
        hace = lambda m: (datetime.now(timezone.utc) - timedelta(minutes=m)).strftime('%Y-%m-%dT%H:%M:%SZ')
        self.closed['merged_at'] = hace(5)  # mergear lo está cerrando
        self.scan()
        self.assertEqual(self.messages(), [])
        self.assertEqual(json.loads(self.path.read_text())['status'],'delivered')
        self.closed['merged_at'] = hace(umbrales.POR_DEFECTO["gracia_cierre_min"] + 1)
        self.scan()
        self.assertEqual(json.loads(self.path.read_text())['status'],'closed')

    def test_legacy_busca_solo_rama_y_no_avisa_cerrado_sin_merge(self):
        # El reconciliador no consulta gh por rama: solo mira git. Sin merge,
        # no cierra ni avisa; con merge, cierra por la primitiva.
        del self.delivery['pr'];self.save()
        self.closed['merged_at']=None
        self.assertEqual(self.scan(),[])
        self.assertEqual(self.messages(),[])
        self.assertEqual(json.loads(self.path.read_text())['status'],'delivered')
        self.closed['merged_at']='2026-11-06T22:16:28Z'
        self.scan()
        self.assertEqual(json.loads(self.path.read_text())['status'],'closed')
        self.assertEqual(self.messages(),[])

    def test_recibo_closed_preview_vivo_avisa_sin_matar(self):
        self.delivery.update(status='closed',preview={'pid':3503,'port':3106})
        self.save()
        alive=SimpleNamespace(alive=lambda preview:True)
        with patch.dict(sys.modules,{'preview_process':alive}):self.scan()
        self.assertEqual(self.messages(),[])
        self.assertEqual(json.loads(self.path.read_text()),self.delivery)

    def test_recibo_closed_preview_apagado_o_incierto_no_inventa_aviso(self):
        self.delivery.update(status='closed',preview={'pid':3503,'port':3106})
        self.save()
        with patch.dict(sys.modules,{'preview_process':SimpleNamespace(alive=lambda preview:False)}):
            self.assertEqual(self.scan(),[])
        with patch.dict(sys.modules,{'preview_process':SimpleNamespace(alive=lambda preview:(_ for _ in ()).throw(ValueError('PID ajeno')))}):
            self.assertEqual(self.scan(),[])
        self.assertEqual(self.messages(),[])
        self.assertEqual(json.loads(self.path.read_text()),self.delivery)

    def test_una_entrega_rota_no_impide_aviso_pr_abierto_ni_otra_entrega(self):
        self.pages=[[pull(2)]]
        (self.path.parent/'mal.delivery').write_text('{roto')
        result=self.scan()
        self.assertEqual(len(self.messages()),1)
        self.assertTrue(any('PO avisado' in line for line in result))

    def test_no_acepta_pr_de_otro_repo_o_rama_y_preserva_recibo(self):
        for change in [{'base':{'ref':'main','repo':{'full_name':'other/app'}}},
                       {'head':{'ref':'other-branch'}}, {'number':2}]:
            original=self.closed.copy();self.closed.update(change)
            self.assertEqual(self.scan(),[])
            self.closed=original
        self.assertEqual(self.messages(),[])
        self.assertEqual(json.loads(self.path.read_text())['status'],'closed')
        self.assertTrue(self.path.exists())

    def test_pr_transplantado_usa_rama_registrada_por_po(self):
        self.delivery['pr_branch']='sim185-pr';self.save()
        self.closed['head']['ref']='sim185-pr'
        self.scan()
        self.assertEqual(self.messages(),[])
        recibo=json.loads(self.path.read_text())
        self.assertEqual(recibo['status'],'closed',recibo)

    def test_fallo_api_por_entrega_no_impide_open_y_reintenta(self):
        self.pages=[[pull(2)]]
        original=self.gh
        def fail(repo,*args):
            if args[-1].endswith('/pulls/1'):raise ValueError('GH 503 cierre')
            return original(repo,*args)
        with patch.object(pr_watch,'_gh',side_effect=fail):
            result=self.scan()
        self.assertTrue(any('PO avisado' in line for line in result))
        self.assertEqual(len(self.messages()),1)
        self.scan();self.assertEqual(len(self.messages()),1)  # mismo head, un solo aviso

    def test_cierre_recupera_envio_tras_fallo_estado(self):
        from worktree import close as dw_cierre
        fallo=[True]
        original=dw_cierre.close
        def cierre_una_vez(*args,**kwargs):
            if fallo[0]:
                fallo[0]=False
                raise ValueError('fallo al persistir cierre')
            return original(*args,**kwargs)
        with patch.object(dw_cierre,'close',side_effect=cierre_una_vez):
            self.scan()
        recibo=json.loads(self.path.read_text())
        self.assertEqual(recibo['status'],'delivered')
        self.assertEqual(recibo['excepcion']['regla'],'reconciliar')
        avisos = inbox.messages(str(self.root),'PM-x')
        self.assertEqual(len(avisos),1)  # un solo [encargo] al PM
        self.assertIn('[encargo]',avisos[0].text)
        with patch.object(dw_cierre,'close',side_effect=cierre_una_vez) as espia:
            self.scan()
        espia.assert_called_once()
        self.assertEqual(json.loads(self.path.read_text())['status'],'closed')
        self.assertEqual(len(inbox.messages(str(self.root),'PM-x')),1)

    # --- RECIBO-PR-TERMINAL: candados del cierre desde `delivered` con pr ---

    def abiertas(self):
        return [d[0] for d in inbox._entregas_abiertas(str(self.root))]

    def preparar_chokepoint(self,en_main=True):
        """Entrega real + dw.cierre real, con las fronteras de sistema dobladas."""
        from contextlib import ExitStack
        import worktree.deploy as despliegue
        import worktree.preview_process as preview_process
        from worktree import close as dw_cierre
        request=self.delivery['id']
        directorio=str(self.base/'.scrum-worktrees'/self.repo.name/request)
        os.makedirs(directorio,exist_ok=True)
        (Path(directorio)/'resultado.txt').write_text('entrega\n')
        entry={'id':request,'project':str(self.repo),'ticket':'SIM','pm':'PM-x',
               'session':'ses-'+request,'branch':f'dev/{request}','base':'d'*40,
               'gestion':str(self.root.parent),'directory':directorio}
        with (self.root/'.lanzar'/'log').open('a') as f:
            f.write(json.dumps(entry)+'\n')
        self.delivery.update({k:entry[k] for k in
                              ('id','project','branch','base','gestion','directory','session')})
        self.delivery.update(commit='a'*40,pr=1,pr_repo='owner/app',
                             pr_branch=entry['branch'],pr_head='a'*40)
        self.closed['head']['ref']=entry['branch']
        self.save()
        self.directorio=directorio
        self.git_llamados=[]
        self.retirados=[]
        en_main_set={('b'*40,'b'*40),('d'*40,'b'*40)}
        if en_main:
            en_main_set.add(('a'*40,'b'*40))
            self.en_main.update({'a'*40, 'b'*40, 'd'*40})

        def git_falso(repo,*args):
            self.git_llamados.append(args)
            if args==('fetch','origin','main'):return ''
            if args==('rev-parse','refs/heads/main'):return 'b'*40
            if args==('rev-parse','refs/remotes/origin/main'):return 'b'*40
            if args==('rev-parse','HEAD'):return 'a'*40
            if args==('worktree','list','--porcelain'):return ''
            if args[:2]==('update-ref','-d'):return ''
            raise AssertionError(f'git inesperado: {args!r}')

        def run_falso(*args,**kwargs):
            cmd=list(args[0])
            if cmd[-2:]==['--verify','refs/remotes/origin/main']:
                return subprocess.CompletedProcess(cmd,0,'b'*40+'\n','')
            if cmd[-2:]==['--verify',f"refs/heads/{entry['branch']}"]:
                return subprocess.CompletedProcess(cmd,0,'a'*40+'\n','')
            if len(cmd)>=2 and cmd[-2]=='--verify' and 'refs/remotes/origin/' in cmd[-1]:
                return subprocess.CompletedProcess(cmd,1,'','')
            if 'config' in cmd:
                return subprocess.CompletedProcess(cmd,0,'https://github.com/owner/app.git\n','')
            if len(cmd)>3 and cmd[3]=='fetch':
                return subprocess.CompletedProcess(cmd,0,'','')
            raise AssertionError(f'run inesperado: {cmd!r}')

        def retirar(proyecto,directory,forzado=False):
            self.retirados.append(directory)
            shutil.rmtree(directory,ignore_errors=True)

        pila=ExitStack();self.addCleanup(pila.close)
        pila.enter_context(patch.object(dw_cierre,'_entry',return_value=entry))
        pila.enter_context(patch.object(dw_cierre,'receipt',return_value=self.path))
        pila.enter_context(patch.object(dw_cierre,'_idle',return_value=None))
        pila.enter_context(patch.object(dw_cierre,'_commit',side_effect=lambda proyecto,valor:valor))
        pila.enter_context(patch.object(dw_cierre,'git',side_effect=git_falso))
        pila.enter_context(patch.object(nucleo,'git',side_effect=git_falso))
        pila.enter_context(patch('subprocess.run',side_effect=run_falso))
        pila.enter_context(patch.object(dw_cierre,'metadata',return_value={k:entry[k] for k in
                          ('id','project','branch','base','gestion','directory')}))
        pila.enter_context(patch.object(dw_cierre,'_clean',return_value=None))
        pila.enter_context(patch.object(nucleo,'_clean',return_value=None))
        pila.enter_context(patch.object(dw_cierre,'_integrated',return_value=None))
        pila.enter_context(patch.object(dw_cierre,'_ancestor',
                          side_effect=lambda proyecto,viejo,nuevo:(viejo,nuevo) in en_main_set))
        pila.enter_context(patch.object(inbox,'launch_lock'))
        pila.enter_context(patch.object(dw_cierre,'_preview_extra',return_value=None))
        pila.enter_context(patch.object(dw_cierre,'revertir_integra',return_value=None))
        pila.enter_context(patch.object(dw_cierre,'_retirar_worktree',side_effect=retirar))
        pila.enter_context(patch.object(dw_cierre,'_traer_main',return_value=None))
        pila.enter_context(patch.object(despliegue,'estado',return_value={'estado':'sin_estado'}))
        pila.enter_context(patch.object(despliegue,'aviso',return_value=''))
        pila.enter_context(patch.object(preview_process,'stop',return_value=None))
        return entry

    def test_recibo_con_pr_mergeada_deja_de_aparecer_en_abiertas(self):
        self.preparar_chokepoint()
        self.closed['merge_commit_sha']='b'*40
        self.assertEqual(self.abiertas(),['SIM-185--001'])
        self.scan()
        recibo=json.loads(self.path.read_text())
        self.assertEqual(recibo['status'],'closed')
        self.assertEqual(self.abiertas(),[])
        lineas,_=self.oportunidades()
        self.assertFalse(any('PR #1' in linea for linea in lineas))

    def test_recibo_con_pr_cerrada_tambien_deja_de_aparecer(self):
        self.preparar_chokepoint(en_main=False)
        self.closed['state']='closed';self.closed['merged_at']=None
        self.scan()
        recibo=json.loads(self.path.read_text())
        self.assertEqual(recibo['status'],'descartado')
        self.assertEqual(recibo['motivo'],'PR #1 cerrada sin merge')
        self.assertEqual(self.abiertas(),[])
        self.assertEqual(self.messages(),[])  # no hay aviso de cierre pendiente

    def test_recibo_con_pr_abierta_sigue_apareciendo(self):
        self.closed['state']='open';self.closed.pop('merged_at',None)
        self.scan()
        self.assertEqual(json.loads(self.path.read_text())['status'],'delivered')
        self.assertEqual(self.abiertas(),['SIM-185--001'])

    def test_transicion_parte_de_delivered_con_pr_y_queda_excluida(self):
        self.preparar_chokepoint(en_main=False)
        antes=json.loads(self.path.read_text())
        self.assertEqual((antes['status'],antes['pr']),('delivered',1))
        self.closed['state']='closed';self.closed['merged_at']=None
        self.scan()
        despues=json.loads(self.path.read_text())
        self.assertEqual((despues['status'],despues['motivo']),
                         ('descartado','PR #1 cerrada sin merge'))
        self.assertNotIn('SIM-185--001',self.abiertas())

    # --- R2: candados del chokepoint (rojo sobre main, verde con el fix) ---

    def test_cierre_mergeado_por_chokepoint_retira_worktree_y_rama(self):
        from worktree import close as dw_cierre
        self.preparar_chokepoint()
        self.closed['merge_commit_sha']='b'*40
        original=dw_cierre.close
        with patch.object(dw_cierre,'close',side_effect=original) as espia:
            self.scan()
        espia.assert_called_once()
        self.assertEqual(espia.call_args.args[:3],(str(self.root),self.delivery['id'],'a'*40))
        self.assertNotIn('synchronize',espia.call_args.kwargs)  # sin fetch propio
        self.assertEqual(json.loads(self.path.read_text())['status'],'closed')
        self.assertFalse(Path(self.directorio).exists())
        self.assertEqual(self.retirados,[self.directorio])
        self.assertIn(('update-ref','-d',f"refs/heads/dev/{self.delivery['id']}",'a'*40),
                      self.git_llamados)
        self.assertEqual(self.abiertas(),[])

    def test_cierre_cerrado_sin_merge_pasa_por_descartar(self):
        from worktree import close as dw_cierre
        self.preparar_chokepoint(en_main=False)
        self.closed['state']='closed';self.closed['merged_at']=None
        original=dw_cierre.descartar
        with patch.object(dw_cierre,'descartar',side_effect=original) as espia:
            self.scan()
        espia.assert_called_once()
        self.assertEqual(espia.call_args.args[:3],
                         (str(self.root),self.delivery['id'],'PR #1 cerrada sin merge'))
        recibo=json.loads(self.path.read_text())
        self.assertEqual((recibo['status'],recibo['motivo']),
                         ('descartado','PR #1 cerrada sin merge'))
        self.assertFalse(Path(self.directorio).exists())
        self.assertEqual(self.abiertas(),[])
        self.assertEqual(self.messages(),[])

    def test_pr_mergeada_con_linea_no_escribe_status_y_avisa_comando_de_linea(self):
        from worktree import lines as dw_lineas
        self.delivery['linea']='urgencias-x';self.save()
        self.closed['merge_commit_sha']='b'*40
        with patch.object(dw_lineas,'close_line') as cerrar:
            self.scan()
        cerrar.assert_called_once_with(str(self.root),'urgencias-x','b'*40,'')
        self.assertEqual(self.messages(),[])  # sin aviso manual: cierra el reconciliador
        self.assertEqual(json.loads(self.path.read_text())['status'],'delivered')
        self.assertEqual(self.abiertas(),[self.delivery['id']])

    # --- RECIBO-PR-TERMINAL: candados de línea quieta (M-2096/M-2114) ---

    def preparar_linea(self,minutos):
        self.delivery['linea']='urgencias-x';self.save()
        (self.root/'.lineas').mkdir(exist_ok=True)
        (self.root/'.lineas'/'urgencias-x.json').write_text(json.dumps({
            'linea':'urgencias-x','pm':'PM-urgencias','branch':'pm/urgencias-x'}))
        hace=time.time()-minutos*umbrales.SEG_POR_MIN
        os.utime(self.path,(hace,hace))

    def oportunidades(self,estado=None,today=None,filas=None):
        return inbox._oportunidades(str(self.root),'',
            today or datetime.datetime.now().astimezone(),None,
            estado if estado is not None else {},filas or {},{},lanz=[])

    def lanzamiento(self,ticket,pm,linea,session):
        entry={'id':ticket+'--001','ticket':ticket,'pm':pm,'linea':linea,
               'session':session,'branch':'pm/'+linea}
        with (self.root/'.lanzar'/'log').open('a') as f:
            f.write(json.dumps(entry)+'\n')

    def test_linea_quieta_31_min_aviso_y_29_min_ninguno(self):
        self.closed['state']='open';self.closed.pop('merged_at',None)
        self.preparar_linea(29)
        lineas,_=self.oportunidades()
        self.assertFalse(any('línea quieta' in linea for linea in lineas))
        self.preparar_linea(31)
        lineas,flags=self.oportunidades()
        self.assertTrue(any('línea quieta: urgencias-x' in linea for linea in lineas))
        self.assertTrue(any('lineas quietas por PM: PM-urgencias 1' in flag for flag in flags))

    def test_linea_que_espera_decision_del_dueno_no_avisa(self):
        self.closed['state']='open';self.closed.pop('merged_at',None)
        self.preparar_linea(31)
        antiguo=(datetime.datetime.now().astimezone()-datetime.timedelta(minutes=31)).strftime(inbox.FMT)
        # OBLIGACION-ABIERTA: la [decisión-dueño] del PO es respuesta ya dada
        # (enmienda #797); la obligación abierta que exime la línea es un
        # [bloqueo] de dev sin respuesta citada.
        (self.root/'PM-urgencias.md').write_text(
            inbox.HEADER.format(pm='PM-urgencias')
            + f'| M-1 | dev-X | {antiguo} | [bloqueo] urgencias-x: ¿descartamos? | unread |\n')
        corte=(datetime.datetime.now().astimezone()-datetime.timedelta(minutes=60)).strftime(inbox.FMT)
        lineas,_=self.oportunidades(estado={'corte_arranque':corte})
        self.assertFalse(any('línea quieta' in linea for linea in lineas))

    # LINEA-QUIETA-POR-LINEA: rojo sin el fix; el PM tiene otro dev busy en OTRA
    # línea, pero la entrega de urgencias-x lleva 31 min sin integrar.
    def test_otro_dev_del_pm_no_exime_linea_con_entrega_sin_integrar(self):
        self.closed['state']='open';self.closed.pop('merged_at',None)
        self.delivery['commit']='c'*40;self.save()
        self.preparar_linea(31)
        self.lanzamiento('SIM','PM-urgencias','urgencias-x','ses-idle')
        self.lanzamiento('OTRA','PM-urgencias','otra-linea','ses-busy')
        filas=[('EP','SIM',['','','','in progress','',''])]
        ocupo={'PM-urgencias':['OTRA']}  # SIM idle, OTRA busy en otra línea
        with patch.object(inbox,'_devs_corriendo',return_value=ocupo):
            lineas,_=self.oportunidades(filas=filas)
        self.assertTrue(any('línea quieta: urgencias-x' in l and 'sin integrar' in l
                            and 'descarta' not in l for l in lineas),lineas)
        avisos=self.avisos_linea()
        self.assertEqual(len(avisos),1)
        self.assertIn('entrega cccccccccccc sin integrar',avisos[0].text)
        self.assertIn('--retry',avisos[0].text)
        self.assertIn(f'[linea-quieta:urgencias-x:{"c"*12}]',avisos[0].text)
        self.assertNotIn('descarta',avisos[0].text)
        with patch.object(inbox,'_devs_corriendo',return_value=ocupo):
            self.oportunidades(filas=filas)
        self.assertEqual(len(self.avisos_linea()),1)

    def test_dev_busy_en_la_misma_linea_no_avisa(self):
        self.closed['state']='open';self.closed.pop('merged_at',None)
        self.preparar_linea(31)
        self.lanzamiento('SIM','PM-urgencias','urgencias-x','ses-busy')
        with patch.object(inbox,'_devs_corriendo',return_value={'PM-urgencias':['SIM']}):
            lineas,_=self.oportunidades()
        self.assertFalse(any('línea quieta' in l for l in lineas),lineas)
        self.assertEqual(self.avisos_linea(),[])

    def test_aviso_de_linea_quieta_no_se_repite_en_el_mismo_estado(self):
        self.closed['state']='open';self.closed.pop('merged_at',None)
        self.preparar_linea(31)
        self.oportunidades()
        avisos=self.avisos_linea()
        self.assertEqual(len(avisos),1)
        self.oportunidades()
        self.assertEqual(len(self.avisos_linea()),1)

    # M-775: la firma de dedup incluye la entrega. Primera entrega quieta -> 1
    # aviso; repetir la pasada -> 0 nuevos; entrega nueva quieta -> 1 mas.
    def test_clave_por_entrega_dedup_y_nueva_entrega_avisa(self):
        self.closed['state']='open';self.closed.pop('merged_at',None)
        self.delivery['commit']='c'*40
        self.preparar_linea(31)
        self.oportunidades()
        self.assertEqual(len(self.avisos_linea()),1)
        self.oportunidades()
        self.assertEqual(len(self.avisos_linea()),1)
        self.delivery['commit']='d'*40
        self.preparar_linea(31)
        self.oportunidades()
        avisos=self.avisos_linea()
        self.assertEqual(len(avisos),2)  # antes la 2a entrega quedaba muda
        self.assertIn(f'[linea-quieta:urgencias-x:{"c"*12}]',avisos[0].text)
        self.assertIn(f'[linea-quieta:urgencias-x:{"d"*12}]',avisos[1].text)

    def test_clave_por_entrega_vacia_sin_entrega_pendiente(self):
        self.closed['state']='open';self.closed.pop('merged_at',None)
        self.delivery['linea_integrada']=True
        self.preparar_linea(31)
        self.oportunidades()
        avisos=self.avisos_linea()
        self.assertEqual(len(avisos),1)
        self.assertIn('[linea-quieta:urgencias-x:vacía]',avisos[0].text)

if __name__=='__main__':unittest.main()
