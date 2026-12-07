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
            return older in self.en_main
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

    # --- RECIBO-PR-TERMINAL: candados del cierre desde `delivered` con pr ---

    def abiertas(self):
        return [d[0] for d in inbox._entregas_abiertas(str(self.root))]


    def test_recibo_con_pr_abierta_sigue_apareciendo(self):
        self.closed['state']='open';self.closed.pop('merged_at',None)
        self.scan()
        self.assertEqual(json.loads(self.path.read_text())['status'],'delivered')
        self.assertEqual(self.abiertas(),['SIM-185--001'])

if __name__=='__main__':unittest.main()
