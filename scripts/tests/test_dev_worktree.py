import json
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from integracion import integracion, salta_en_rapido
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw import cierre as dw_cierre, entrega as dw_entrega, gate as dw_gate, lineas as dw_lineas, nucleo as dw_nucleo, preview as dw_preview, registro as dw_registro
import _junit_falso  # JUnit mínimo de los gates falsos (JUNIT-OBLIGATORIO)
import gate_cola  # noqa: E402
import dev_worktree as dw
import gate_cola
import install
import inbox
import harness
import pr_watch
import wake_nucleo
import worktree_fixture
import repo_base

CANDADO_GLOBAL = True


# Un repo plantilla por suite, no por test. El repo base (con su remoto bare y su
# gestión) se arma una vez; cada test arranca de una copia de esa plantilla en el
# MISMO path absoluto, así que no hay que reescribir .scrum.toml, el gate ni el
# insteadOf del remote. La copia se renueva en setUp: ningún test ve mutaciones del anterior.
_FIXTURE_TEMPS = []
_BASE = None
_PLANTILLA = None


def _construir_base(base):
    """Repositorio base, remoto bare y gestión: lo que antes se repetía en cada setUp."""
    project = base / 'app'
    project.mkdir()
    root = base / 'gestion/inbox'
    (root / '.lanzar').mkdir(parents=True)
    worktree_fixture.registrar_pms(root, 'PM-calidad', 'PM-a', 'PM-ui', 'PM-test', 'PM-feed', 'PM-otro')

    def git(*args):
        return subprocess.run(['git', '-C', str(project), *args],
                              capture_output=True, text=True, check=True).stdout.strip()

    git('init', '-q', '-b', 'main')
    # Config y remote se escriben en .git/config: son archivos, no procesos.
    repo_base.escribir_config(project, f'''[user]
\temail = fixture@example.test
\tname = Fixture
[core]
\thooksPath = /dev/null
[remote "origin"]
\turl = https://github.com/owner/app.git
\tfetch = +refs/heads/*:refs/remotes/origin/*
''')
    (project / '.scrum.toml').write_text(
        f'gestion = "{root.parent}"\njunit = "reports/junit.xml"\nmerge_autoriza = ["po", "tecnica"]\n'
        'compartidos = ["scripts/dev_worktree.py", "scripts/tests/__init__.py", '
        '"scripts/tests/integracion.py", "scripts/verificar-commit.sh", ".scrum.toml"]\n')
    (project / '.gitignore').write_text('node_modules/\n')
    install.install(project)
    gate = project / 'scripts/verificar-commit.sh'
    gate.write_text(f'''#!/bin/sh
{_junit_falso.comando()}
printf "%s\\n" "$1" >> "{base}/gate.log"
test ! -e "{base}/gate-red"
''')
    git('add', '.')
    git('commit', '-qm', 'Base del fixture')
    # Los worktrees nacen de origin/main recién traído: el fixture trae su origin bare local.
    bare = base / 'origin.git'
    subprocess.run(['git', 'init', '-q', '--bare', str(bare)], check=True, capture_output=True)
    repo_base.escribir_config(project, f'[url "{bare}"]\n\tinsteadOf = https://github.com/owner/app.git\n')
    git('push', '-q', 'origin', 'main')


def _fixture_base():
    """Par (base viva, plantilla) del proceso; lo crea el primer test que lo pide."""
    global _BASE, _PLANTILLA
    if _BASE is None:
        base_temp = tempfile.TemporaryDirectory(prefix='dw-base-')
        plantilla_temp = tempfile.TemporaryDirectory(prefix='dw-plantilla-')
        base = Path(base_temp.name).resolve()
        plantilla = Path(plantilla_temp.name).resolve()
        _construir_base(base)
        repo_base.clonar(plantilla, origen=base)
        _BASE, _PLANTILLA = base, plantilla
        _FIXTURE_TEMPS.extend((base_temp, plantilla_temp))
    return _BASE, _PLANTILLA


def _restaurar_copia(base, plantilla):
    shutil.rmtree(base)
    repo_base.clonar(base, origen=plantilla)


class HarnessEstadoFixture:
    """Doble mínimo del puerto para los estados que consulta el núcleo."""

    def __init__(self):
        self.estados = {}

    def crear(self, root):
        return self

    def estado(self, sid):
        if sid not in self.estados:
            raise KeyError(sid)
        return {"estado": self.estados[sid]}

    def lanzar(self, pedido):
        pedido["ejecutar"]([], pedido["prompt"], pedido["directorio"],
                           pedido["al_observar"],
                           lambda line: json.loads(line).get("sessionID"))


# Servidores simulados del candado TEST-PREVIEW-HUERFANO: se guardan con
# referencia para que el GC no emita ResourceWarning; los baja el cleanup.
_HUERFANOS_SIMULADOS = []


def _parchear(caso, parche):
    """Arranca un doble en `caso` y lo registra para que SIEMPRE se restaure.

    Aislamiento (R3): antes los dobles se parcheaban en setUp y se restauraban
    solo en tearDown. unittest NO llama a tearDown si setUp falló a mitad, así
    que un doble ya arrancado (gh, gate, harness, os.environ) quedaba vivo y el
    siguiente test leía el estado del anterior: el root del fixture es común a
    todas las clases, de modo que un `_pedidos_de_pr` sobre entregas ajenas
    hacía que `mergear` rechazara con «sin pedido». addCleanup corre aunque
    setUp falle o el test lance, así que el estado global no se filtra.
    Function de modulo: varias clases mezclan el fixture por asignación en vez
    de heredar, y no tendrían el método.
    """
    doble = parche.start()
    caso.addCleanup(parche.stop)
    return doble


class DevWorktreeFixture:
    """Fixture compartido sin metodos test: las clases TestCase lo mezclan.

    Antes `GateDescartarTest` heredaba de `DevWorktreeTest` y discovery
    volvia a recoger sus 48 casos con la misma preparacion. Ahora ambas
    clases mezclan este fixture sin heredar casos entre si.
    """

    def setUp(self):
        base, plantilla = _fixture_base()
        _restaurar_copia(base, plantilla)
        self.base = base
        self.project = self.base / 'app'
        self.root = self.base / 'gestion/inbox'
        self.pr_number = 1
        self.pr_branch = None
        self.pr_sha = None
        self.gh_mock = _parchear(self, patch.object(pr_watch, '_gh', side_effect=self.gh))
        # GATE-PROCESO-POR-PEDIDO: el gate corre en un hijo, pero estos dobles
        # viven en este proceso; se dobla el lanzador y se desactiva el disparo
        # al encolar para que ningún hilo de fondo drene antes del test.
        _parchear(self, patch.object(gate_cola, '_correr_hijo',
                                     side_effect=lambda g, p: gate_cola._ejecutar(p)))
        _parchear(self, patch.object(gate_cola, '_despertar', lambda g: None))
        # SKILL-AL-DIA: el post del merge actualiza la skill instalada con pull;
        # en tests se espía (no se toca la skill real ni la red).
        self.skill_mock = patch.object(dw_cierre, '_actualizar_skill_instalada')
        self.skill = _parchear(self, self.skill_mock)
        # ENTREGA-SUITE: entregar corre el gate sobre el commit; en tests se dobla
        # (ningún test que entrega lanza la suite; test_entrega_suite lo configura).
        self.entrega_gate_mock = patch.object(dw_entrega, '_gate')
        self.entrega_gate = _parchear(self,self.entrega_gate_mock).gate
        self.temporal_original = dw_gate._correr_en_temporal
        def correr_temporal(*args, **kwargs):
            extras = dict(kwargs.get('extra_env') or {})
            extras.update({k: os.environ[k] for k in ('CONTEO', 'GATE_PID') if k in os.environ})
            kwargs['extra_env'] = extras
            return self.temporal_original(*args, **kwargs)
        self.temporal_mock = _parchear(self,
            patch.object(dw_gate, '_correr_en_temporal', side_effect=correr_temporal))
        self.database = self.base/'runtime.db'
        self.harness_estado = HarnessEstadoFixture()
        self.harness_mock = _parchear(self, patch.object(
            harness, 'cargar',
            return_value=type('HarnessLoader', (), {
                'CAPACIDADES': frozenset({harness.LANZAR}),
                'crear': lambda _self, root: self.harness_estado,
            })(),
        ))
        self.env = _parchear(self, patch.dict(os.environ, {'OPENCODE_DB':str(self.database)}))

    def tearDown(self):
        # R3: los dobles ya se restauran con addCleanup en _parchear (incluso si
        # setUp falló a mitad). Se conserva el método porque otras clases mezclan
        # el fixture por asignación (`tearDown = DevWorktreeFixture.tearDown`).
        pass

    def gh(self, repo, *args):
        if getattr(self, 'gh_extra', None) and args[:2] in (('pr', 'view'), ('pr', 'merge')):
            return self.gh_extra(*args)
        if args == ('repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'):
            return 'owner/app'
        if len(args) == 2 and args[0] == 'api' and args[1].endswith('/statuses'):
            return json.dumps(getattr(self, 'statuses', []))
        if args == ('api', 'repos/owner/app/deployments?per_page=100'):
            return json.dumps(getattr(self, 'deployments', []))
        self.assertEqual(args, ('api', f'repos/owner/app/pulls/{self.pr_number}'))
        return json.dumps({'number': self.pr_number, 'state': getattr(self, 'pr_state', 'open'),
            'html_url': f'https://github.com/owner/app/pull/{self.pr_number}',
            'base': {'ref': 'main', 'repo': {'full_name': 'owner/app'}},
            'head': {'ref': self.pr_branch, 'sha': self.pr_sha, 'repo': {'full_name': 'owner/app'}}})

    def register_pr(self, entry, sha, pr=1, branch=None, linea=False, sin_rojo=None):
        self.pr_number, self.pr_sha, self.pr_branch = pr, sha, branch or entry['branch']
        self.approve_head(pr, sha)
        resultado = dw_registro.register_pr(str(self.root), entry['id'], pr, sha,
                                            via_linea=linea, sin_rojo=sin_rojo)
        # GATE-COLA: el gate corre en la cola visible; el fixture drena como
        # el worker para que el flujo (preview, mergear, cierre) siga viendo
        # el recibo completo, igual que con el gate inline.
        if isinstance(resultado, dict) and resultado.get("status") == "gate-encolado":
            gestion = str(self.root.parent)
            gate_cola.avanzar(gestion)
            pedido = next((p for p in gate_cola._leer(gestion)
                           if p.get("id") == resultado["gate_pedido"]), None)
            if (pedido or {}).get("estado") != "ok":
                raise ValueError((pedido or {}).get("detalle") or "gate en rojo")
            return json.loads(dw_nucleo.receipt(str(self.root), entry['id']).read_text())
        return resultado

    def approve_head(self, pr, sha):
        path = self.root.parent / '.sesiones' / 'aprobaciones.jsonl'
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open('a', encoding='utf-8') as f:
            for por in ('po', 'tecnica'):
                f.write(json.dumps({'pr': pr, 'sha': sha, 'por': por}) + '\n')

    def git(self, *args, repo=None):
        result = subprocess.run(['git','-C',str(repo or self.project),*args], capture_output=True,text=True,check=True)
        return result.stdout.strip()

    def launch(self, request='T-1--PM-test--001', linea=None):
        entry={'id':request,'project':str(self.project),'ticket':'T-1','pm':'PM-test','session':'ses_'+request}
        if linea:
            entry['linea']=linea
        entry.update(dw_entrega.prepare(str(self.root),entry))
        with (self.root/'.lanzar/log').open('a') as f:f.write(json.dumps(entry)+'\n')
        self.harness_estado.estados[entry['session']] = 'inactiva'
        return entry

    def commit(self, entry, text='entrega'):
        path=Path(entry['directory'])/'resultado.txt'
        path.write_text(text+'\n')
        # ROJO-EN-REGISTRO: registrar-pr corre el rojo acotado a los tests que
        # toca el PR; sin test que falle sin el fix no registra. El fixture
        # trae su propio detector: existe solo con la entrega.
        test = Path(entry['directory'])/'test_resultado.py'
        test.write_text("import pathlib,unittest\nclass T(unittest.TestCase):\n"
                        "    def test_existe(self):\n"
                        "        self.assertTrue(pathlib.Path('resultado.txt').is_file())\n")
        self.git('add','resultado.txt','test_resultado.py',repo=entry['directory'])
        self.git('commit','-qm','Entrega del fixture',repo=entry['directory'])
        return self.git('rev-parse','HEAD',repo=entry['directory'])

    def deliver(self, entry, sha):
        data = dw_entrega.deliver(str(self.root),entry['id'],sha,entry['directory'])
        self.register_pr(entry, sha)
        dw_preview.register_preview(str(self.root),entry['id'],1,None,None,None,None)
        return json.loads(dw_nucleo.receipt(str(self.root),entry['id']).read_text())

    def close(self, entry):
        return dw_cierre.close(str(self.root),entry['id'],self.git('rev-parse','main'),str(self.database))

    def integrate(self, entry):
        self.git('merge','--ff-only',entry['branch'])
        self.git('update-ref','refs/remotes/origin/main','refs/heads/main')  # M-277: integrado significa en origin/main

    def evict_gate_cache(self):
        # GATE-CACHE: registrar-pr ya dejó el árbol verde en la caché (scrum-gate-verde) y
        # cerrar lo reutiliza sin re-correr. Para probar que cerrar corre el gate ante un
        # árbol no cacheado (caché local, no viaja con el repo), se evicta aquí.
        comunes = self.git('rev-parse','--path-format=absolute','--git-common-dir')
        (Path(comunes)/'scrum-gate-verde').unlink(missing_ok=True)


@salta_en_rapido
class DevWorktreeTest(DevWorktreeFixture, unittest.TestCase):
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
        reporte=gestion/'epic-x/reports/T-1.md';reporte.parent.mkdir();reporte.write_text('SHA: ejemplo\n')
        with self.assertRaisesRegex(ValueError,'no cita el SHA'):dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'])
        (self.project/'resultado.txt').write_text('main avanzó\n')
        self.git('add','resultado.txt');self.git('commit','-qm','main toca lo mismo')
        reporte.write_text(f'SHA: {sha}\n')
        with self.assertRaisesRegex(ValueError,'Decisiones fuera del ticket'):dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'])
        reporte.write_text(f'SHA: {sha}\n## Decisiones fuera del ticket\nNinguna.\n')
        err=io.StringIO()
        with contextlib.redirect_stderr(err):self.assertEqual(dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'])['commit'],sha)
        self.assertIn('main cambió resultado.txt',err.getvalue())

    def test_sin_entrega_o_integracion_no_se_retira(self):
        e=self.launch();sha=self.commit(e)
        with self.assertRaisesRegex(ValueError,'falta una entrega'):self.close(e)
        self.deliver(e,sha)
        with self.assertRaisesRegex(ValueError,'no está integrado'):self.close(e)
        self.assertTrue(Path(e['directory']).exists())
        # GATE-CACHE: registrar-pr ya corrió el gate una vez; cerrar falló antes del gate.
        self.assertEqual((self.base/'gate.log').read_text().splitlines(),[sha])

    def test_sesion_activa_y_worktree_sucio_preservan_entrega(self):
        # M-154: cerrar ya no corre el gate (sin suites aunque la marca roja
        # exista); la sesión no observada como idle y el worktree sucio siguen
        # bloqueando el retiro.
        e=self.launch();sha=self.commit(e);self.deliver(e,sha);self.integrate(e)
        (self.base/'gate-red').touch()  # marca roja: el cierre ya no la mira
        self.harness_estado.estados[e['session']] = 'ocupada'
        with self.assertRaisesRegex(ValueError,'idle'):self.close(e)
        self.harness_estado.estados[e['session']] = 'inactiva'
        (Path(e['directory'])/'resultado.txt').write_text('edición posterior')
        with self.assertRaisesRegex(ValueError,'sin commit'):self.close(e)
        self.assertTrue(Path(e['directory']).exists())
        (Path(e['directory'])/'resultado.txt').write_text('entrega\n')
        with patch.object(dw_cierre, 'gate', side_effect=AssertionError('cerrar no corre el gate')) as gate:
            result=self.close(e)
        gate.assert_not_called()
        self.assertEqual(result['status'],'closed')
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'],self.git('branch','--list'))
        self.assertEqual((self.base/'gate.log').read_text().split(),[sha])  # solo registrar-pr

    def test_verde_retira_solo_despues_de_integrar_y_verificar_sha(self):
        e=self.launch();sha=self.commit(e);self.deliver(e,sha);self.integrate(e)
        result=self.close(e)
        self.assertEqual(result['status'],'closed')
        self.assertEqual(result['verified'],sha)
        self.assertEqual((self.base/'gate.log').read_text().strip(),sha)
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'],self.git('branch','--list'))
        self.assertEqual(result,self.close(e))
        self.assertEqual((self.base/'gate.log').read_text().splitlines(),[sha])
        self.assertEqual(result['despliegue']['estado'],'sin_estado')

    def test_cierre_registra_integrado_sin_desplegar_por_cupo(self):
        # Candado 2026-11-10: Vercel rechazó #84/#85/#81 por cupo y el cierre no lo vio.
        e=self.launch();sha=self.commit(e);self.deliver(e,sha);self.integrate(e)
        self.statuses=[{'context':'Vercel','state':'failure',
                        'description':'Deployment rate limited — retry in 24 hours.'}]
        result=self.close(e)
        self.assertEqual(result['status'],'closed')
        self.assertEqual(result['despliegue']['estado'],'bloqueado_cupo')
        guardado=json.loads(dw_nucleo.receipt(str(self.root),e['id']).read_text())
        self.assertEqual(guardado['despliegue']['estado'],'bloqueado_cupo')

    def test_runtime_desconocido_o_timestamps_iguales_no_autorizan_retiro(self):
        e=self.launch();sha=self.commit(e);self.deliver(e,sha);self.integrate(e)
        self.harness_estado.estados.pop(e['session'])
        with self.assertRaisesRegex(ValueError,'idle'):self.close(e)
        with self.assertRaisesRegex(ValueError,'idle'):self.close(e)
        self.assertTrue(Path(e['directory']).exists())
        # GATE-CACHE: registrar-pr ya corrió el gate una vez; cerrar falló en idle, antes del gate.
        self.assertEqual((self.base/'gate.log').read_text().splitlines(),[sha])

    def test_sesion_borrada_por_el_reap_no_bloquea_el_cierre(self):
        e=self.launch();sha=self.commit(e);self.deliver(e,sha);self.integrate(e)
        self.harness_estado.estados.pop(e['session'])
        (self.root/'.lanzar'/'.aviso-dev').write_text(e['session']+'\n')
        self.close(e)
        self.assertFalse(Path(e['directory']).exists())

    def test_cherry_pick_integrado_es_valido(self):
        e=self.launch();sha=self.commit(e);self.deliver(e,sha)
        (self.project/'otro.txt').write_text('otra entrega')
        self.git('add','otro.txt');self.git('commit','-qm','Otro commit en main')
        self.git('cherry-pick',sha)
        integrated=self.git('rev-parse','main')
        self.assertNotEqual(integrated,sha)
        self.assertEqual(self.close(e)['verified'],integrated)

    def reubicar(self, entry, modo=None):
        return dw_cierre.rebase(str(self.root), entry['id'], str(self.database), modo)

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
        self.assertEqual(data['reubicada'],[{'desde':sha_b,'sobre':self.git('rev-parse','main')}])
        self.git('merge-base','--is-ancestor','main',nuevo)
        self.register_pr(b,nuevo)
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
        self.assertEqual(self.git('rev-parse','HEAD~1',repo=b['directory']),self.git('rev-parse','main'))
        self.assertEqual(data['reubicada'][0]['desde'],sha_b)
        self.assertEqual(self.reubicar(b),data)
        sha_c=self.commit(c,'versión C')
        dw_entrega.deliver(str(self.root),c['id'],sha_c,c['directory'])
        with self.assertRaisesRegex(ValueError,'conflicto'):self.reubicar(c)
        restaurado=self.reubicar(c,'abortar')
        self.assertEqual(self.git('rev-parse','HEAD',repo=c['directory']),sha_c)
        self.assertEqual(restaurado['commit'],sha_c)
        self.assertNotIn('reubicando',restaurado)

    def test_reubicar_exige_dev_terminado(self):
        a=self.launch();sha=self.commit(a);dw_entrega.deliver(str(self.root),a['id'],sha,a['directory'])
        self.harness_estado.estados[a['session']] = 'ocupada'
        with self.assertRaisesRegex(ValueError,'idle'):self.reubicar(a)

    def test_cerrar_acepta_sha_ancestro_que_contiene_el_merge(self):
        # M-154 (caso dream-f8): main avanzó tras el merge; cerrar con el SHA
        # integrado (ancestro de main que contiene el merge, no el tip exacto)
        # cierra sin correr suites y sin rechazar.
        e=self.launch();sha=self.commit(e);self.deliver(e,sha);self.integrate(e)
        viejo=self.git('rev-parse','main')
        (self.project/'ajeno.txt').write_text('avance posterior\n')
        self.git('add','ajeno.txt');self.git('commit','-qm','Avance posterior en main')
        self.assertNotEqual(self.git('rev-parse','main'),viejo)
        with patch.object(dw_cierre, 'gate',
                          side_effect=AssertionError('cerrar no corre el gate')) as gate:
            result=dw_cierre.close(str(self.root),e['id'],viejo,str(self.database))
        gate.assert_not_called()
        self.assertEqual((result['status'],result['verified']),('closed',viejo))
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'],self.git('branch','--list'))
        self.assertEqual((self.base/'gate.log').read_text().split(),[sha])  # solo registrar-pr

    def test_cerrar_rechaza_sha_que_no_contiene_la_entrega(self):
        # M-154: un SHA de main anterior al merge no contiene la entrega y se
        # rechaza con validación barata, antes de tocar nada.
        e=self.launch();previo=self.git('rev-parse','main');sha=self.commit(e)
        self.deliver(e,sha);self.integrate(e)
        with patch.object(dw_cierre, 'gate',
                          side_effect=AssertionError('cerrar no corre el gate')) as gate:
            with self.assertRaisesRegex(ValueError,'no está integrado'):
                dw_cierre.close(str(self.root),e['id'],previo,str(self.database))
        gate.assert_not_called()
        self.assertTrue(Path(e['directory']).exists())
        self.assertIn(e['branch'],self.git('branch','--list'))

    def test_sin_registro_de_preview_cierra_si_esta_en_main(self):
        # Ampliación 2: sin sellos de pr/preview pero con el commit en main,
        # cerrar retira igual y lo registra como integracion-en-main.
        e=self.launch();sha=self.commit(e)
        dw_entrega.deliver(str(self.root),e['id'],sha,e['directory']);self.integrate(e)
        result=self.close(e)
        self.assertEqual(result['status'],'closed')
        self.assertEqual(result['cerrado-por'],f"integracion-en-main {self.git('rev-parse','main')}")
        self.assertFalse(Path(e['directory']).exists())

    def test_sin_registro_de_preview_fuera_de_main_rechaza(self):
        e=self.launch();sha=self.commit(e)
        dw_entrega.deliver(str(self.root),e['id'],sha,e['directory'])
        with self.assertRaisesRegex(ValueError,'falta registrar preview'):self.close(e)
        self.assertTrue(Path(e['directory']).exists())

    def test_preview_que_no_termina_conserva_entrega(self):
        e=self.launch();sha=self.commit(e);self.deliver(e,sha);self.integrate(e)
        path=dw_nucleo.receipt(str(self.root),e['id']);data=json.loads(path.read_text())
        data['preview']={'pid':123,'port':3106,'cwd':e['directory'],'started':'original','sha':sha}
        path.write_text(json.dumps(data))
        with patch('preview_process.stop',side_effect=ValueError('preview aún activo')):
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
        for parte in ('PR #1', e['id'].split('--')[0], 'ver reporte T-1.md',
                      'decisiones: - jszip pasa a dependencia directa', f'[pr:owner/app#1@{sha}]'):
            self.assertIn(parte, texto)
        self.assertLessEqual(len(texto), 300)
        self.assertNotIn('Qué mirar con sesión', texto)
        self.assertNotIn('Logbook', texto)
        self.assertTrue(pr_watch._already_delivered(self.root, f'[pr:owner/app#1@{sha}]'))
        self.register_pr(e, sha)
        self.assertEqual(len(inbox.messages(str(self.root), 'PO')), 1)

    def _gh_con_prs(self, prs):
        """_gh falso con varios PRs: {numero: {state, merged, merged_at, head, branch}}."""
        def gh(repo, *args):
            if args == ('repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'):
                return 'owner/app'
            if len(args) == 2 and args[0] == 'api':
                if args[1] == 'repos/owner/app/deployments?per_page=100':
                    return json.dumps(getattr(self, 'deployments', []))
                for number, info in prs.items():
                    if args[1] == f'repos/owner/app/pulls/{number}':
                        return json.dumps({'number': number, 'state': info['state'],
                            'merged': info.get('merged', False), 'merged_at': info.get('merged_at'),
                            'html_url': f'https://github.com/owner/app/pull/{number}',
                            'base': {'ref': 'main', 'repo': {'full_name': 'owner/app'}},
                            'head': {'ref': info['branch'], 'sha': info['head'],
                                     'repo': {'full_name': 'owner/app'}}})
            raise AssertionError(f'gh inesperado: {args!r}')
        return patch.object(pr_watch, '_gh', side_effect=gh)

    def _entrega_con_pr1(self):
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha, pr=1)
        return e, self.commit(e, 'segunda')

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

    def test_mergear_mergea_el_head_revisado_cierra_y_avisa_al_pm_una_vez(self):
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        merges = []
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.assertEqual(args[-2:], ('--match-head-commit', self.pr_sha))
                self.git('merge', '--ff-only', e['branch']); merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        with self.assertRaisesRegex(ValueError, 'registra el preview'):
            dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        self.pr_sha = e['base']  # alguien empujó otro head después de la revisión del PM
        with self.assertRaisesRegex(ValueError, 'head del PR cambió'):
            dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(merges, [])
        self.pr_sha = sha
        with patch.object(dw_cierre, 'sync_main'):
            result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
            self.assertEqual(result['status'], 'closed')
            self.assertEqual(len(merges), 1)
            avisos = inbox.messages(str(self.root), 'PM-test')
            # GATE-COLA: el worker avisa su gate ok y el merge avisa el integrado.
            self.assertEqual(sum('T-1 integrado: PR #1 mergeado' in a.text for a in avisos), 1)
            self.skill.assert_called_once()  # el merge trae la skill instalada al día
            self.skill.reset_mock()
            dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))  # reintento idempotente
        self.assertEqual(len(merges), 1)
        self.assertEqual(sum('T-1 integrado' in a.text for a in inbox.messages(str(self.root), 'PM-test')), 1)
        self.skill.assert_not_called()  # ya mergeado: no repite el post
        self.assertFalse(Path(e['directory']).exists())

    def test_mergear_trae_el_merge_commit_remoto_antes_de_cerrar(self):
        # 2026-11-18: el merge de los PR 70 y 73 quedó hecho en GitHub, pero el cierre falló con
        # «unknown revision»: el merge commit nace en el remoto y mergear lo buscaba sin traerlo.
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        self.git('push', '-q', 'origin', e['branch'])
        remoto = self.base/'merge-remoto'
        self.git('clone', '-q', str(self.base/'origin.git'), str(remoto))
        merges = []
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):  # como GitHub: merge commit solo en origin
                self.git('-c', 'user.name=t', '-c', 'user.email=t@t', 'merge', '-q', '--no-ff',
                         '-m', 'Merge PR 1', f'origin/{e["branch"]}', repo=remoto)
                self.git('push', '-q', 'origin', 'main', repo=remoto); merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN', 'mergeCommit':
                               {'oid': self.git('rev-parse', 'main', repo=remoto)} if merges else None})
        self.gh_extra = gh_extra
        self.assertEqual(dw_cierre.mergear(str(self.root), None, 1, str(self.database))['status'], 'closed')
        self.skill.assert_called_once()

    def test_mergear_al_dia_no_corre_suites(self):
        # Punto 4 (merge sin ceremonia): mergear solo verifica y mergea. Con
        # _rojo_sin_fix espiado, un PR al día cierra sin llamar a ninguna
        # suite: las corridas del gate quedan en la de registrar-pr (el cierre
        # reutiliza el verde por árbol sin re-correr) y deja su fila
        # mergear-total con total_s 0.
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        self.assertEqual((self.base / 'gate.log').read_text().split(), [sha])
        self.git('push', '-q', 'origin', e['branch'])
        self.pr_sha = sha
        merges = []
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.assertEqual(args[-2:], ('--match-head-commit', sha))
                self.git('merge', '-q', '--ff-only', args[-1])
                self.git('push', '-q', 'origin', 'main')  # como GitHub: el merge nace en el remoto
                merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        with patch.object(dw_cierre, 'sync_main'), \
                patch.object(dw_cierre, '_rojo_sin_fix',
                             side_effect=AssertionError('mergear no corre el rojo')) as rojo:
            result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(result['status'], 'closed')
        self.assertEqual(len(merges), 1)
        rojo.assert_not_called()
        # Ninguna suite corrió en mergear: ni el merge ni el cierre agregaron
        # corridas (el cierre reutilizó el verde cacheado de registrar-pr).
        self.assertEqual((self.base / 'gate.log').read_text().split(), [sha])
        totales = [json.loads(linea) for linea in sesiones.read_text().splitlines()
                   if json.loads(linea).get('etapa') == 'mergear-total']
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]['resultado'], totales[0]['total_s'], totales[0]['etapas']),
                         ('ok', 0, {}))
        self.assertEqual((totales[0]['motivo'], totales[0]['regate']), ('al-dia', 'requerido'))
        self.skill.assert_called_once()  # al día también trae la skill al día

    def test_merge_pr_no_llama_a_gate_ni_rojo(self):
        # SUITE-AL-MERGEAR: la fase de merge corre la completa sobre el head
        # revisado (una vez; el reuso por árbol lo hace gate()), sin rojo.
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        self.git('push', '-q', 'origin', e['branch'])
        self.pr_sha = sha
        merges = []
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.git('merge', '-q', '--ff-only', args[-1]); merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw_cierre, 'gate', return_value=sha) as gate, \
                patch.object(dw_cierre, '_rojo_sin_fix',
                             side_effect=AssertionError('_merge_pr no corre el rojo')) as rojo:
            fusionado = dw_cierre._merge_pr(str(self.project), 1, lambda: sha, ticket='T-1')
        self.assertEqual(len(merges), 1)
        self.assertEqual(self.git('rev-parse', 'main'), fusionado)
        gate.assert_called_once()
        self.assertEqual((gate.call_args[0][1], gate.call_args[1]['etapa']), (sha, 'mergear'))
        rojo.assert_not_called()
        self.skill.assert_not_called()  # sin post_merge no hay post: ni skill

    def test_mergear_atrasado_sin_solape_mergea_sin_regate(self):
        # MERGE-SIN-REGATE candado 1: main avanzó en archivos que el PR no
        # toca (M ∩ P = ∅, merge-tree limpio, sin COMPARTIDOS): mergea el
        # head registrado con --match-head-commit, sin correr suites, y deja
        # la fila mergear-total con regate omitido. El post trae la skill al
        # día (espiado aquí, no corrido).
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        g = self.git('rev-parse', 'refs/remotes/origin/main')
        filas = [json.loads(linea) for linea in
                 (self.root.parent / '.sesiones' / 'gates.jsonl').read_text().splitlines()]
        gate_ok = [f for f in filas if f.get('pr') == 1 and f.get('etapa') is None
                   and f.get('resultado') == 'ok']
        self.assertEqual(len(gate_ok), 1)
        self.assertEqual((gate_ok[0]['sha'], gate_ok[0]['gate_base']), (sha, g))
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        self.git('push', '-q', 'origin', e['branch'])
        self.pr_sha = sha
        merges = []
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.assertEqual(args[-2:], ('--match-head-commit', sha))
                self.git('merge', '-q', '--no-edit', '-m', 'Merge PR 1', e['branch'])
                self.git('push', '-q', 'origin', 'main')  # como GitHub: el merge nace en el remoto
                merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw_cierre, 'sync_main'), \
                patch.object(dw_cierre, 'gate', return_value=sha) as gate, \
                patch.object(dw_cierre, '_rojo_sin_fix', side_effect=AssertionError('omitido: sin rojo')) as rojo:
            result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(result['status'], 'closed')
        self.assertEqual(len(merges), 1)
        gate.assert_called_once()  # la completa se pide; gate() reusa el árbol ya verde
        self.assertEqual(gate.call_args[1]['etapa'], 'mergear')
        rojo.assert_not_called()
        self.assertEqual((self.base / 'gate.log').read_text().split(), [sha])  # sin gate nuevo
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        totales = [json.loads(linea) for linea in sesiones.read_text().splitlines()
                   if json.loads(linea).get('etapa') == 'mergear-total']
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]['resultado'], totales[0]['motivo'], totales[0]['regate']),
                         ('ok', 'sin-solapamiento', 'omitido'))
        self.skill.assert_called_once()

    def _atrasado_con(self, cambiar_pr, cambiar_main):
        """PR registrado y main avanzado; cada cambio escribe archivos y el helper commitea."""
        e = self.launch()
        cambiar_pr(Path(e['directory']))
        self.git('add', '-A', repo=e['directory'])
        self.git('commit', '-qm', 'cambio del PR', repo=e['directory'])
        sha = self.git('rev-parse', 'HEAD', repo=e['directory'])
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        # ROJO-EN-REGISTRO: registrar-pr corre el rojo acotado; estos candados
        # de MERGE-SIN-REGATE verifican el re-registro atrasado, no el rojo
        # (cubierto en test_rojo_en_registro.py): el doble lo deja pasar.
        with patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            self.register_pr(e, sha)
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        cambiar_main(self.project)
        self.git('add', '-A')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        self.git('push', '-q', 'origin', e['branch'])
        self.pr_sha = sha
        merges = []
        self.gh_extra = lambda *args: (merges.append(args), '')[1] if args[:2] == ('pr', 'merge') \
            else json.dumps({'state': 'MERGED' if merges else 'OPEN',
                             'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        return e, sha, merges

    def test_mergear_atrasado_con_solape_mergea_con_regate(self):
        # PR-ATRASADA-SIN-REBOTE punto 1 (reemplaza al rechazo con solape):
        # main tocó el mismo archivo que el PR (sin conflicto de texto) →
        # el mergear manual corre el regate incremental y mergea, sin
        # re-registrar; la completa se pide en el chokepoint de merge. La fila
        # mergear-total queda en (ok, solapamiento, requerido).
        lineas = [f'linea {i}\n' for i in range(10)]
        (self.project / 'comun.txt').write_text(''.join(lineas))
        self.git('add', 'comun.txt')
        self.git('commit', '-qm', 'base con comun')
        self.git('push', '-q', 'origin', 'main')
        def cambiar_pr(d):
            texto = lineas[:]; texto[0] = 'PR\n'; (d / 'comun.txt').write_text(''.join(texto))
        def cambiar_main(p):
            texto = lineas[:]; texto[9] = 'main\n'; (p / 'comun.txt').write_text(''.join(texto))
        e, sha, merges = self._atrasado_con(cambiar_pr, cambiar_main)
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.assertEqual(args[-2:], ('--match-head-commit', sha))
                self.git('merge', '-q', '--no-edit', '-m', 'Merge PR 1', e['branch'])
                self.git('push', '-q', 'origin', 'main')  # como GitHub: el merge nace en el remoto
                merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        regates = []
        def regate(project, number, head, main, base, causa, detalle, ticket=None, espera=0.0):
            regates.append((causa, detalle))
            return head
        with patch.object(dw_cierre, 'sync_main'), \
                patch.object(dw_cierre, '_gate_regate', side_effect=regate), \
                patch.object(dw_cierre, 'gate', return_value=sha) as gate, \
                patch.object(dw_cierre, '_rojo_sin_fix', side_effect=AssertionError('solape: sin rojo')) as rojo:
            result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
            # GATE-COLA: el regate se encola; el worker lo completa y mergear retoma el cierre.
            self.assertEqual(result['status'], 'gate-encolado')
            hechos = gate_cola.avanzar(str(self.root.parent))
            self.assertEqual(hechos, [(result['gate_pedido'], 'ok')])
            # El worker ya mergeó y cerró: se retoma por pedido (idempotente).
            result = dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual(result['status'], 'closed')
        self.assertEqual(len(merges), 1)
        self.assertEqual(len(regates), 1)
        self.assertEqual(regates[0][0], 'solapamiento')
        gate.assert_called_once()  # completa tras el regate, una sola vez
        self.assertEqual(gate.call_args[1]['etapa'], 'mergear')
        rojo.assert_not_called()
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        totales = [json.loads(linea) for linea in sesiones.read_text().splitlines()
                   if json.loads(linea).get('etapa') == 'mergear-total']
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]['resultado'], totales[0]['motivo'], totales[0]['regate']),
                         ('ok', 'solapamiento', 'requerido'))
        self.skill.assert_called_once()

    def test_mergear_atrasado_que_toca_compartidos_mergea_con_regate(self):
        # PR-ATRASADA-SIN-REBOTE punto 1 (reemplaza al rechazo con
        # COMPARTIDOS): main tocó un COMPARTIDOS (scripts/dev_worktree.py) →
        # el mergear manual corre el regate incremental y mergea, sin suites
        # completas y sin re-registrar.
        def cambiar_pr(d):
            (d / 'resultado.txt').write_text('PR\n')
        def cambiar_main(p):
            scripts = p / 'scripts'
            scripts.mkdir(exist_ok=True)
            (scripts / 'dev_worktree.py').write_text('# gate compartido\n')
        e, sha, merges = self._atrasado_con(cambiar_pr, cambiar_main)
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.assertEqual(args[-2:], ('--match-head-commit', sha))
                self.git('merge', '-q', '--no-edit', '-m', 'Merge PR 1', e['branch'])
                self.git('push', '-q', 'origin', 'main')  # como GitHub: el merge nace en el remoto
                merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        regates = []
        def regate(project, number, head, main, base, causa, detalle, ticket=None, espera=0.0):
            regates.append((causa, detalle))
            return head
        with patch.object(dw_cierre, 'sync_main'), \
                patch.object(dw_cierre, '_gate_regate', side_effect=regate), \
                patch.object(dw_cierre, 'gate', return_value=sha) as gate, \
                patch.object(dw_cierre, '_rojo_sin_fix', side_effect=AssertionError('compartidos: sin rojo')) as rojo:
            result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
            # GATE-COLA: el regate se encola; el worker lo completa y mergear retoma el cierre.
            self.assertEqual(result['status'], 'gate-encolado')
            hechos = gate_cola.avanzar(str(self.root.parent))
            self.assertEqual(hechos, [(result['gate_pedido'], 'ok')])
            # El worker ya mergeó y cerró: se retoma por pedido (idempotente).
            result = dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual(result['status'], 'closed')
        self.assertEqual(len(merges), 1)
        self.assertEqual(len(regates), 1)
        self.assertEqual(regates[0][0], 'compartidos')
        gate.assert_called_once()  # completa tras el regate, una sola vez
        self.assertEqual(gate.call_args[1]['etapa'], 'mergear')
        rojo.assert_not_called()
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        totales = [json.loads(linea) for linea in sesiones.read_text().splitlines()
                   if json.loads(linea).get('etapa') == 'mergear-total']
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]['resultado'], totales[0]['motivo'], totales[0]['regate']),
                         ('ok', 'compartidos', 'requerido'))
        self.skill.assert_called_once()

    def test_mergear_atrasado_sin_fila_de_gate_rechaza_sin_suites(self):
        # MERGE-FUSION: sin G registrado (filas viejas sin sha/gate_base) ya no
        # rebota al PM: la completa corre sobre la fusión limpia y mergea.
        # El nombre histórico se conserva: es la clave de la deuda T1/T3 de
        # `scripts/frontera.txt` (renombrarlo dejaría entradas muertas).
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        viejas = []
        for linea in sesiones.read_text().splitlines():
            fila = json.loads(linea)
            fila.pop('sha', None)
            fila.pop('gate_base', None)
            viejas.append(json.dumps(fila, ensure_ascii=False))
        sesiones.write_text('\n'.join(viejas) + '\n')
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        self.git('push', '-q', 'origin', e['branch'])
        self.pr_sha = sha
        merges = []
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.assertEqual(args[-2:], ('--match-head-commit', sha))
                self.git('merge', '-q', '--no-edit', '-m', 'Merge PR 1', e['branch'])
                self.git('push', '-q', 'origin', 'main')
                merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw_cierre, 'sync_main'), \
                patch.object(dw_cierre, 'gate', return_value=sha) as gate:
            result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(result['status'], 'closed')
        self.assertEqual(len(merges), 1)
        gate.assert_called_once()
        self.assertEqual(gate.call_args[1]['etapa'], 'mergear')
        self.assertNotEqual(gate.call_args.args[1], sha)  # gateó la fusión, no el head
        totales = [json.loads(linea) for linea in sesiones.read_text().splitlines()
                   if json.loads(linea).get('etapa') == 'mergear-total']
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]['resultado'], totales[0]['motivo'], totales[0]['regate']),
                         ('ok', 'sin-solapamiento', 'omitido'))
        self.skill.assert_called_once()

    def test_mergear_atrasado_con_conflicto_pide_reubicar_sin_suites(self):
        # Punto 4 + rescate M-152 (_previa_fusion): si el PR atrasado además
        # trae conflictos de texto, mergear lo dice (reubicar/sincronizar) en
        # segundos, sin suites y sin tocar main ni la rama.
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        (self.project / 'resultado.txt').write_text('main\n')
        self.git('add', 'resultado.txt')
        self.git('commit', '-qm', 'main toca lo mismo')
        self.git('push', '-q', 'origin', 'main')
        main_antes = self.git('rev-parse', 'main')
        self.git('push', '-q', 'origin', e['branch'])
        self.pr_sha = sha
        merges = []
        self.gh_extra = lambda *args: (merges.append(args), '')[1] if args[:2] == ('pr', 'merge') \
            else json.dumps({'state': 'MERGED' if merges else 'OPEN',
                             'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        with patch.object(dw_cierre, 'sync_main'), \
                patch.object(dw_cierre, 'gate', side_effect=AssertionError('conflicto: sin gate')) as gate, \
                patch.object(dw_cierre, '_rojo_sin_fix', side_effect=AssertionError('conflicto: sin rojo')) as rojo:
            with self.assertRaisesRegex(ValueError, 'conflictos de texto') as ctx:
                dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertIn('reubicar', str(ctx.exception))
        self.assertEqual(merges, [])
        self.assertEqual(self.git('rev-parse', 'main'), main_antes)
        self.assertEqual(self.git('rev-parse', e['branch']), sha)
        gate.assert_not_called()
        rojo.assert_not_called()
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        totales = [json.loads(linea) for linea in sesiones.read_text().splitlines()
                   if json.loads(linea).get('etapa') == 'mergear-total']
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]['resultado'], totales[0]['motivo'], totales[0]['regate']),
                         ('error', 'conflicto', 'requerido'))
        self.skill.assert_not_called()

    def test_registrar_pr_head_atrasado_limpio_se_registra_tal_cual(self):
        # SYNC-SOLO-CONFLICTO (reemplaza el rechazo del punto 4): main avanzó
        # sin conflicto → el pedido suelto se registra con su head, sin reubicar.
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        sha2 = self.commit(e, 'segunda')
        self.assertEqual(self.register_pr(e, sha2)['pr_head'], sha2)
        self.assertNotEqual(self.git('merge-base', 'origin/main', sha2), self.git('rev-parse', 'origin/main'))

    def _proyecto_descubrimiento(self):
        # Punto 6: gate por descubrimiento + 2 módulos sintéticos (test_foo
        # importa prod_foo; test_otro no importa nada) + el compartido
        # scripts/dev_worktree.py para el candado correspondiente.
        (self.project / 'scripts' / 'tests').mkdir(parents=True, exist_ok=True)
        (self.project / 'scripts' / 'prod_foo.py').write_text('VALOR = 1\n')
        (self.project / 'scripts' / 'dev_worktree.py').write_text('X = 1\n')
        (self.project / 'scripts' / 'tests' / 'test_foo.py').write_text(
            'import sys\nfrom pathlib import Path\nimport unittest\n'
            'sys.path.insert(0, str(Path(__file__).resolve().parents[1]))\n'
            'import prod_foo\n'
            'class T(unittest.TestCase):\n'
            '    def test_valor(self): self.assertEqual(prod_foo.VALOR, 1)\n')
        (self.project / 'scripts' / 'tests' / 'test_otro.py').write_text(
            'import unittest\nclass T(unittest.TestCase):\n    def test_ok(self): pass\n')
        # M-242: el universo real tiene ~600 modulos de test; con solo 2,
        # 1 modulo cambiado daba 1/2 = 0,5 y el gate pedia la completa.
        # Relleno sin imports: la seleccion sigue siendo solo test_foo y la
        # fraccion queda 1/10 < 0,5. No cambia ningun assert.
        for i in range(8):
            (self.project / 'scripts' / 'tests' / f'test_relleno_{i:02d}.py').write_text(
                'import unittest\nclass T(unittest.TestCase):\n    def test_ok(self): pass\n')
        with open(self.project / '.scrum.toml', 'a', encoding='utf-8') as f:
            f.write('gate = "python3 -m unittest discover -s scripts/tests"\n')
        _junit_falso.escribir(self.project)  # el gate corre sobre el SHA: el XML viaja en el commit
        self.git('add', '.')
        self.git('commit', '-qm', 'gate por descubrimiento + modulos')
        self.git('push', '-q', 'origin', 'main')

    def _corregir_en_rama(self, e, relativo, texto):
        ruta = Path(e['directory']) / relativo
        ruta.write_text(texto)
        self.git('add', relativo, repo=e['directory'])
        self.git('commit', '-qm', 'correccion', repo=e['directory'])
        return self.git('rev-parse', 'HEAD', repo=e['directory'])

    def _filas_gate(self):
        sesiones = self.root.parent / '.sesiones' / 'gates.jsonl'
        return [json.loads(linea) for linea in sesiones.read_text().splitlines() if linea.strip()]

    def _entrega_solo_py(self):
        e = self.launch()
        sha = self._corregir_en_rama(e, 'scripts/prod_foo.py', 'VALOR = 1\nOTRO = 2\n')
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        return e, sha

    def _entregar_espiando(self, e, sha):
        comandos = []
        real = dw_gate._correr_con_tope
        def espiar(args, cwd, env, tope):
            comandos.append(args)
            return real(args, cwd, env, tope)
        # El fixture dobla `dw_entrega._gate` (entrega sin suite); esta entrega
        # sí gatea de verdad en el worker, así que se devuelve el módulo real.
        with patch.object(dw_gate, '_correr_con_tope', side_effect=espiar), \
             patch.object(dw_entrega, '_gate', dw_gate):
            resultado = dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
            self.assertEqual(resultado['status'], 'gate-encolado')
            hechos = gate_cola.avanzar(str(self.root.parent))
            self.assertEqual(hechos, [(resultado['gate_pedido'], 'ok')])
        return [c[-1] for c in comandos]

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

    def test_registro_siempre_completo_aunque_diff_de_un_modulo(self):
        # SUITE-AL-MERGEAR (invierte GATE-DOS-NIVELES): el registro corre la
        # selección de la entrega sobre el head exacto; la completa en mergear.
        self._proyecto_descubrimiento()
        e, sha = self._entrega_solo_py()
        with patch.object(dw_gate, 'gate',
                          side_effect=AssertionError('registro: suite completa')) as completa, \
             patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            vigente = self.register_pr(e, sha)
        completa.assert_not_called()
        self.assertEqual(vigente['pr_head'], sha)
        inc = [f for f in self._filas_gate()
               if f.get('sha') == sha and f.get('etapa') == 'incremental']
        self.assertEqual(len(inc), 1)
        self.assertEqual((inc[0]['resultado'], inc[0]['modo']),
                         ('ok-incremental', 'incremental'))

    def test_registro_completo_aunque_main_avance_con_ajeno(self):
        # Main avanzó con algo ajeno y la rama lo trajo: el registro corre la
        # selección sobre el head ya sincronizado; la completa queda en mergear.
        self._proyecto_descubrimiento()
        e, _ = self._entrega_solo_py()
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        self.git('merge', '-q', '--no-edit', 'origin/main', repo=e['directory'])
        head = self.git('rev-parse', 'HEAD', repo=e['directory'])
        with patch.object(dw_gate, 'gate',
                          side_effect=AssertionError('registro: suite completa')) as completa, \
             patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            vigente = self.register_pr(e, head)
        completa.assert_not_called()
        self.assertEqual(vigente['pr_head'], head)
        inc = [f for f in self._filas_gate()
               if f.get('sha') == head and f.get('etapa') == 'incremental']
        self.assertEqual(len(inc), 1)
        self.assertEqual((inc[0]['resultado'], inc[0]['modo']),
                         ('ok-incremental', 'incremental'))

    def test_seleccion_gate_solo_importadores_directos(self):
        # Paso 8: el cierre transitivo elegía 60 de 71 archivos. test_baz importa
        # prod_baz, que importa prod_foo: un cambio en prod_foo no lo corre.
        self._proyecto_descubrimiento()
        (self.project / 'scripts' / 'prod_baz.py').write_text('import prod_foo\n')
        (self.project / 'scripts' / 'tests' / 'test_baz.py').write_text(
            'import unittest\nimport prod_baz\nclass T(unittest.TestCase):\n    def test_ok(self): pass\n')
        self.git('add', '.')
        self.git('commit', '-qm', 'transitivo')
        self.git('push', '-q', 'origin', 'main')
        e = self.launch()
        head = self._corregir_en_rama(e, 'scripts/prod_foo.py', 'VALOR = 2\n')
        seleccion = dw_gate._seleccion_gate(str(self.project), None, head, 1)
        self.assertEqual(seleccion[0], 'incremental')
        self.assertEqual(seleccion[2], ['test_foo'])

    def test_seleccion_gate_incluye_el_bootstrap_de_la_suite(self):
        # Protocolo de tests: `unittest mod...` no carga scripts/tests/__init__.py (aislamiento
        # del candado, tope, guard de procesos) si ningún módulo elegido importa `tests`. El
        # test que lo importa corre siempre que el gate sea selectivo.
        self._proyecto_descubrimiento()
        (self.project / 'scripts' / 'tests' / 'test_00_boot.py').write_text('import tests\n')
        self.git('add', '.')
        self.git('commit', '-qm', 'bootstrap')
        self.git('push', '-q', 'origin', 'main')
        e = self.launch()
        head = self._corregir_en_rama(e, 'scripts/prod_foo.py', 'VALOR = 2\n')
        seleccion = dw_gate._seleccion_gate(str(self.project), None, head, 1)
        self.assertEqual(seleccion[0], 'incremental')
        self.assertEqual(seleccion[2], ['test_00_boot', 'test_foo'])

    def test_registrar_pr_incremental_compartidos_suite_completa(self):
        # Punto 6, candado 2: un diff que toca COMPARTIDOS corre suite completa.
        self._proyecto_descubrimiento()
        e = self.launch(); base = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], base, e['directory'])
        self.register_pr(e, base)
        head = self._corregir_en_rama(e, 'scripts/dev_worktree.py', 'X = 2\n')
        with patch.object(dw_gate, '_gate_incremental',
                          side_effect=AssertionError('compartidos: suite completa')) as inc:
            self.register_pr(e, head)
        inc.assert_not_called()
        completas = [f for f in self._filas_gate()
                     if f.get('sha') == head and f.get('etapa') is None]
        self.assertEqual(len(completas), 1)
        self.assertEqual(completas[0]['resultado'], 'ok')

    def test_seleccion_gate_no_py_siempre_completa(self):
        # M-181 (bloqueante): los tests leen guard.js, shell_guard.js,
        # umbrales.json, SKILL.md y references/*.md, invisibles al grafo de
        # imports de .py. Base con fallo identificado + corrección solo en
        # guard.js → suite completa (motivo «el diff toca no-.py»), aunque el
        # fallo del base apunte a un módulo.
        self._proyecto_descubrimiento()
        (self.project / 'scripts' / 'guard.js').write_text('export default 1;\n')
        self.git('add', '.')
        self.git('commit', '-qm', 'guard rastreado')
        self.git('push', '-q', 'origin', 'main')
        e = self.launch(); base = self.commit(e)
        head = self._corregir_en_rama(e, 'scripts/guard.js', 'export default 2;\n')
        fila = {"inicio": "2026-11-20T00:00:00-03:00", "proyecto": "app", "ticket": "T-1",
                "pr": 1, "sha": base, "espera_s": 0.0, "duracion_s": 300,
                "resultado": "rojo", "fallos": ["test_foo"], "carga_1m": 0.0}
        sesiones = self.root.parent / '.sesiones'
        sesiones.mkdir(parents=True, exist_ok=True)
        with open(sesiones / 'gates.jsonl', 'a', encoding='utf-8') as f:
            f.write(json.dumps(fila) + "\n")
        self.assertEqual(dw_gate._seleccion_gate(str(self.project), base, head, 1),
                         ("completa", "el diff toca no-.py"))

    def _mock_varios_prs(self, fijos):
        # Punto 7: gh que sirve pulls/N desde `fijos`
        # {pr: {'branch': rama, 'sha': sha o callable, 'state': 'open'}}.
        def gh(repo, *args):
            if args == ('repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner'):
                return 'owner/app'
            if len(args) == 2 and args[0] == 'api' and args[1].endswith('/statuses'):
                return json.dumps(getattr(self, 'statuses', []))
            if args == ('api', 'repos/owner/app/deployments?per_page=100'):
                return json.dumps(getattr(self, 'deployments', []))
            if len(args) == 2 and args[0] == 'api' and '/pulls/' in args[1]:
                n = int(args[1].rsplit('/', 1)[-1])
                v = fijos[n]
                sha = v['sha']() if callable(v['sha']) else v['sha']
                return json.dumps({'number': n, 'state': v.get('state', 'open'),
                    'html_url': f'https://github.com/owner/app/pull/{n}',
                    'base': {'ref': 'main', 'repo': {'full_name': 'owner/app'}},
                    'head': {'ref': v['branch'], 'sha': sha, 'repo': {'full_name': 'owner/app'}}})
            raise AssertionError(f'gh inesperado en punto 7: {args!r}')
        # El fixture guarda el patcher en gh_mock: el mock activo es pr_watch._gh.
        pr_watch._gh.side_effect = gh

    def _linea_con_entrega(self, name, request, comun, texto):
        # Una entrega de un solo archivo: dos líneas solo solapan si tocan el
        # mismo `comun` (el commit genérico con resultado.txt solaparía todo).
        self.abrir_linea(name)
        e = self.launch(request, linea=name)
        Path(e['directory'], comun).write_text(texto)
        self.git('add', comun, repo=e['directory'])
        self.git('commit', '-qm', f'toca {comun}', repo=e['directory'])
        sha = self.git('rev-parse', 'HEAD', repo=e['directory'])
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        dw_lineas.integrate(str(self.root), e['id'], str(self.database))
        return e, self.git('rev-parse', f'pm/{name}')

    def test_registrar_pr_linea_atrasada_sin_conflicto_no_sincroniza(self):
        # SYNC-SOLO-CONFLICTO (reemplaza el punto 7.1): head atrasado sin
        # conflicto → se registra el head tal cual; la rama no recibe merge de
        # main ni push (sincronizar creaba un head nuevo y un gate de más).
        e, base = self._linea_con_entrega('repost', 'T-1--PM-test--001', 'comun.txt', 'uno\n')
        self._mock_varios_prs({1: {'branch': 'pm/repost',
                                   'sha': lambda: self.git('rev-parse', 'pm/repost')}})
        # ROJO-EN-REGISTRO: el candado verifica la autosincronización, no el
        # rojo (cubierto en test_rojo_en_registro.py): el doble lo deja pasar.
        with patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            self.assertEqual(self.register_pr(e, base, branch='pm/repost', linea=True)['pr_head'], base)
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        head_viejo = self.git('rev-parse', 'pm/repost')
        with patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            vigente = self.register_pr(e, head_viejo, branch='pm/repost', linea=True)
        self.assertEqual(vigente['pr_head'], head_viejo)
        self.assertEqual(self.git('rev-parse', 'pm/repost'), head_viejo)
        self.assertNotIn('Sincroniza pm/repost con main',
                         self.git('log', '--format=%s', '-n', '1', 'pm/repost'))
        self.assertEqual(self.git('for-each-ref', 'refs/remotes/origin/pm/repost'), '')  # sin push

    def test_registrar_pr_linea_atrasada_con_conflicto_rechaza_sin_gate(self):
        # Punto 7.1, candado 2: head atrasado con conflicto → rechazo rápido
        # con la lista de archivos, sin gate.
        e, base = self._linea_con_entrega('repost', 'T-1--PM-test--001', 'comun.txt', 'línea\n')
        self._mock_varios_prs({1: {'branch': 'pm/repost',
                                   'sha': lambda: self.git('rev-parse', 'pm/repost')}})
        # ROJO-EN-REGISTRO: el primer registro es preparación (el doble deja
        # pasar el rojo); el candado es el rechazo por conflicto sin gate.
        with patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            self.register_pr(e, base, branch='pm/repost', linea=True)
        (self.project / 'comun.txt').write_text('main dice otra cosa\n')
        self.git('add', 'comun.txt')
        self.git('commit', '-qm', 'main toca lo mismo')
        self.git('push', '-q', 'origin', 'main')
        head_viejo = self.git('rev-parse', 'pm/repost')
        with patch.object(dw_gate, 'gate',
                          side_effect=AssertionError('conflicto: 0 llamadas a gate')), \
             patch.object(dw_gate, '_gate_incremental',
                          side_effect=AssertionError('conflicto: 0 llamadas a incremental')):
            with self.assertRaisesRegex(ValueError, r'con conflicto en \(comun\.txt\)'):
                self.register_pr(e, head_viejo, branch='pm/repost', linea=True)
        data = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertEqual(data['pr_head'], base)  # el rechazo no registra

    def test_registrar_pr_solapa_con_otro_abierto_rechaza_sin_gate(self):
        # Punto 7.2, candado 3: otro PR registrado y abierto toca los mismos
        # archivos → rechazo rápido «espera el merge de PR N (archivos: …)»,
        # sin gate (suite simulada: 0 llamadas).
        ea, head_a = self._linea_con_entrega('alfa', 'T-1--PM-test--001', 'comun.txt', 'alfa\n')
        eb, head_b = self._linea_con_entrega('beta', 'T-2--PM-test--002', 'comun.txt', 'beta\n')
        self._mock_varios_prs({1: {'branch': 'pm/alfa', 'sha': head_a},
                               2: {'branch': 'pm/beta', 'sha': head_b}})
        # ROJO-EN-REGISTRO: el primer registro es preparación (el doble deja
        # pasar el rojo); el candado es el rechazo por solape sin gate.
        # El rechazo por solape corre antes que el rojo: el segundo registro
        # no necesita el doble.
        with patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            self.assertEqual(self.register_pr(ea, head_a, pr=1, branch='pm/alfa', linea=True)['pr_head'],
                             head_a)
        with patch.object(dw_gate, 'gate',
                          side_effect=AssertionError('solape: 0 llamadas a gate')), \
             patch.object(dw_gate, '_gate_incremental',
                          side_effect=AssertionError('solape: 0 llamadas a incremental')):
            with self.assertRaisesRegex(ValueError, r'espera el merge de PR 1 \(archivos: .*comun\.txt.*\)'):
                self.register_pr(eb, head_b, pr=2, branch='pm/beta', linea=True)

    def test_registrar_pr_sin_solapamiento_gatea_normal(self):
        # Punto 7.2, candado 4: sin archivos en común con otro PR abierto →
        # gate normal y registro.
        ea, head_a = self._linea_con_entrega('alfa', 'T-1--PM-test--001', 'comun.txt', 'alfa\n')
        eb, head_b = self._linea_con_entrega('beta', 'T-2--PM-test--002', 'otro.txt', 'beta\n')
        self._mock_varios_prs({1: {'branch': 'pm/alfa', 'sha': head_a},
                               2: {'branch': 'pm/beta', 'sha': head_b}})
        # ROJO-EN-REGISTRO: estos registros son preparación para el candado de
        # solape (cubierto el rojo en test_rojo_en_registro.py): el doble lo
        # deja pasar y el gate corre de verdad.
        with patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            self.register_pr(ea, head_a, pr=1, branch='pm/alfa', linea=True)
        with patch.object(dw_gate, 'gate', wraps=dw_gate.gate) as g, \
                patch.object(dw_registro, '_rojo_sin_fix', return_value=None):
            vigente = self.register_pr(eb, head_b, pr=2, branch='pm/beta', linea=True)
        self.assertEqual(g.call_count, 1)
        self.assertEqual(vigente['pr_head'], head_b)

    def test_mergear_sin_pedido_se_rechaza_y_no_hay_retoque_propio(self):
        # PO-TECNICO punto 3 (enmienda 15:0x): se borra el retoque propio. Un PR sin
        # pedido se rechaza con el mensaje que manda crear el pedido con un PM;
        # ni se mide el tope ni se corre el gate sobre el head.
        e = self.launch(); head = self.commit(e)       # rama del PO; nadie la registró como pedido
        merges, self.agrega = [], dw_cierre.TOPE_RETOQUE + 1
        self.approve_head(7, head)
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.assertEqual(args[-2:], ('--match-head-commit', head))
                self.git('merge', '--ff-only', e['branch']); merges.append(args)
                return ''
            if 'state,mergeCommit' in args:
                return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                                   'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
            return json.dumps({'state': 'OPEN', 'baseRefName': 'main', 'headRefOid': head, 'additions': self.agrega})
        self.gh_extra = gh_extra
        sin_pedido = 'sin pedido: no hay retoque propio; crea el pedido con un PM'
        with self.assertRaisesRegex(ValueError, sin_pedido):          # antes: agrega 151 líneas
            dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertFalse((self.base/'gate.log').exists())             # sin retoque: ni se compila
        self.agrega = dw_cierre.TOPE_RETOQUE
        (self.base/'gate-red').touch()
        with self.assertRaisesRegex(ValueError, sin_pedido):          # antes: gate rechazado
            dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertEqual(merges, [])                                  # rechazado: main intacto
        (self.base/'gate-red').unlink()
        with patch.object(dw_cierre, 'sync_main'):
            with self.assertRaisesRegex(ValueError, sin_pedido):      # antes: mergeaba
                dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertEqual(len(merges), 0)                              # antes: (True, head, 1)
        self.assertFalse((self.base/'gate.log').exists())             # antes: gate.log == [head, head]

    def test_mergear_sin_pedido_rechaza_head_atrasado_y_verde(self):
        # PO-TECNICO punto 3 (enmienda 15:0x): sin pedido no hay retoque, así que
        # ni el head atrasado ni el head al día llegan a mergear ni a compilar.
        e = self.launch(); viejo = self.commit(e)
        (self.project/'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt'); self.git('commit', '-qm', 'ajeno'); self.git('push', '-q', 'origin', 'main')
        main_antes = self.git('rev-parse', 'main')
        self.head, merges = viejo, []
        self.approve_head(7, viejo)
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.git('merge', '--ff-only', e['branch']); merges.append(args)
                return ''
            if 'state,mergeCommit' in args:
                return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                                   'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
            return json.dumps({'state': 'OPEN', 'baseRefName': 'main', 'headRefOid': self.head, 'additions': 3})
        self.gh_extra = gh_extra
        sin_pedido = 'sin pedido: no hay retoque propio; crea el pedido con un PM'
        with self.assertRaisesRegex(ValueError, sin_pedido):     # antes: no está al día con main
            dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertEqual(merges, [])
        self.assertFalse((self.base/'gate.log').exists())       # sin retoque: ni se compila
        self.git('merge', '-q', '--no-edit', 'main', repo=e['directory'])
        self.head = self.git('rev-parse', 'HEAD', repo=e['directory'])
        self.approve_head(7, self.head)
        with patch.object(dw_cierre, 'sync_main'):
            with self.assertRaisesRegex(ValueError, sin_pedido): # antes: mergeaba
                dw_cierre.mergear(str(self.root), None, 7, str(self.database))
        self.assertEqual(len(merges), 0)                         # antes: 1
        self.assertEqual(self.git('rev-parse', 'main'), main_antes)  # antes: self.head
        self.assertFalse((self.base/'gate.log').exists())        # antes: gate.log == [self.head]

    def test_mergear_rechaza_pr_que_borra_assert_sin_motivo_y_lo_acepta_con_candados_ok(self):
        # CANDADOS-GATE (dueño M-344) + CANDADOS-NETO: mergear rechaza el PR que
        # borra una aserción que existe en la base sin --candados-ok; con motivo
        # mergea y el motivo queda en el recibo y en el aviso. El neto se mide
        # contra la base: la demo ya está en main antes del lanzamiento.
        demo = ('import unittest\nclass Demo(unittest.TestCase):\n'
                '    def test_x(self):\n        self.assertEqual(1, 1)\n')
        (self.project/'scripts/tests').mkdir(parents=True, exist_ok=True)
        (self.project/'scripts/tests/test_candado_demo.py').write_text(demo)
        self.git('add', 'scripts/tests/test_candado_demo.py')
        self.git('commit', '-qm', 'base con assert')
        self.git('push', '-q', 'origin', 'main')
        e = self.launch()
        tf = Path(e['directory'])/'scripts/tests/test_candado_demo.py'
        tf.write_text('import unittest\nclass Demo(unittest.TestCase):\n'
                      '    def test_x(self):\n        pass\n')
        self.git('commit', '-qam', 'borra assert sin motivo', repo=e['directory'])
        sha = self.git('rev-parse', 'HEAD', repo=e['directory'])
        # ROJO-EN-REGISTRO: el test modificado pasa sobre la base (no detecta
        # nada), así que el registro exige la excepción declarada; el candado
        # de este test (el --candados-ok de mergear) queda intacto.
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha, sin_rojo='el PR solo debilita un test sin tocar producción; lo cubre --candados-ok')
        dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        merges = []
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.git('merge', '--ff-only', e['branch']); merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        with self.assertRaisesRegex(ValueError, 'candados'):
            dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual(merges, [])  # rechazado: main intacto
        with self.assertRaisesRegex(ValueError, 'candados'):
            dw_cierre.mergear(str(self.root), e['id'], None, str(self.database), '   ')
        self.assertEqual(merges, [])
        with patch.object(dw_cierre, 'sync_main'):
            result = dw_cierre.mergear(str(self.root), e['id'], None, str(self.database),
                                'limpieza: el test no probaba nada')
        self.assertEqual((result['status'], len(merges)), ('closed', 1))
        recibo = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertEqual(recibo.get('candados_ok'), 'limpieza: el test no probaba nada')
        avisos = inbox.messages(str(self.root), 'PM-test')
        # GATE-COLA: el worker avisa el gate ok del registro y el del merge
        # (ahora también encolado), además del aviso de integrado.
        self.assertEqual(len(avisos), 3)
        self.assertTrue(any(a.text.startswith('[aviso] gate ') and ' ok ' in a.text for a in avisos))
        self.assertTrue(any('Candados-ok: limpieza: el test no probaba nada.' in a.text for a in avisos))

    def test_mergear_acepta_rework_del_propio_test_sin_candados_ok(self):
        # CANDADOS-NETO candado 1: agrega un test y luego cambia una aserción de
        # ese test: el neto base..head no borra nada, entra sin --candados-ok.
        e = self.launch()
        tf = Path(e['directory'])/'scripts/tests/test_candado_rework.py'
        tf.parent.mkdir(parents=True, exist_ok=True)
        tf.write_text('import unittest\nclass Rework(unittest.TestCase):\n'
                      '    def test_x(self):\n        self.assertEqual(1, 1)\n')
        self.git('add', 'scripts/tests/test_candado_rework.py', repo=e['directory'])
        self.git('commit', '-qm', 'agrega test con assert', repo=e['directory'])
        tf.write_text('import unittest\nclass Rework(unittest.TestCase):\n'
                      '    def test_x(self):\n        self.assertEqual(1, 2)\n')
        self.git('commit', '-qam', 'rework: corrige su aserción', repo=e['directory'])
        sha = self.git('rev-parse', 'HEAD', repo=e['directory'])
        self.deliver(e, sha)
        merges = []
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.git('merge', '--ff-only', e['branch']); merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw_cierre, 'sync_main'):
            result = dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual((result['status'], len(merges)), ('closed', 1))
        recibo = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertNotIn('candados_ok', recibo)

    def test_preparar_preview_valida_recibo_head_directorio_y_puerto(self):
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id'])
        before = path.read_bytes()
        with patch('preview_process.listeners', return_value=set()):
            result = dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, None, sha)
            self.assertEqual((result['accion'], result['sha'], result['host']), ('arrancar', sha, '127.0.0.1'))
            with self.assertRaisesRegex(ValueError, 'SHA distinto'):
                dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, None, e['base'])
            with self.assertRaisesRegex(ValueError, 'repositorio y SHA'):
                dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, self.project, sha)
        with patch('preview_process.listeners', return_value={12799}):
            with self.assertRaisesRegex(ValueError, 'puerto solicitado'):
                dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, None, sha)
        self.pr_state = 'closed'
        with self.assertRaisesRegex(ValueError, 'ya no está abierto'):
            dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, None, sha)
        self.assertEqual(path.read_bytes(), before)

    def test_preparar_preview_reutiliza_proceso_registrado_sin_abrir_otro_puerto(self):
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id'])
        data = json.loads(path.read_text())
        data['preview'] = {'pid': 12799, 'cwd': e['directory'], 'port': 3148, 'sha': sha}
        path.write_text(json.dumps(data))
        with patch('preview_process.alive', return_value=True), patch(
            'preview_process.listeners', return_value={12799}
        ), patch('preview_process.loopback_listener', return_value=True):
            result = dw_preview.prepare_preview(str(self.root), e['id'], 1, 3150, None, None)
        self.assertEqual((result['accion'], result['port']), ('reutilizar', 3148))
        with patch('preview_process.alive', return_value=False):
            with self.assertRaisesRegex(ValueError, 'registrado obsoleto'):
                dw_preview.prepare_preview(str(self.root), e['id'], 1, 3150, None, None)

    def _npx_falso(self, estado):
        """npx que sirve la portada con `estado` en el puerto pedido, como next dev.

        TEST-PREVIEW-HUERFANO rework: solo los tests que levantan el
        servidor falso pagan el barrido `lsof`. El cleanup se registra
        aquí (cubre cada test que usa `_npx_falso`) en vez de en `setUp`.
        """
        # Solo donde puede nacer un servidor: termina al cerrar el test,
        # pase o falle, todo proceso con cwd en el temporal.
        self.addCleanup(wake_nucleo.terminar_procesos_worktree, str(self.base))
        bin_dir = self.base / 'bin'; bin_dir.mkdir(exist_ok=True)
        npx = bin_dir / 'npx'
        npx.write_text('#!/bin/sh\nwhile [ "$1" != "--port" ]; do shift; done\n'
            f'exec {sys.executable} -c "import http.server as h,sys\n'
            'class R(h.BaseHTTPRequestHandler):\n'
            f'  def do_GET(s): s.send_response({estado}); s.end_headers()\n'
            '  def log_message(s,*a): pass\n'
            'h.HTTPServer((\'127.0.0.1\',int(sys.argv[1])),R).serve_forever()" "$2"\n')
        npx.chmod(0o755)
        return patch.dict(os.environ, {'PATH': f'{bin_dir}:{os.environ["PATH"]}'})

    def test_preview_en_un_comando_arranca_registra_y_reutiliza(self):
        # PREVIEW-TEST-FLAKY: doble de proceso y de portada en vez de servidor
        # real con espera por reloj. Con carga, el arranque real superaba el
        # tope del preview y el gate daba ERROR sin que el diff tocara el
        # preview. El doble responde en la primera pasada del bucle: el test
        # no hace ninguna espera real por reloj.
        with open(self.project / '.gitignore', 'a') as f: f.write('.env\n')
        self.git('commit', '-qam', '.env ignorado'); self.git('push', '-q', 'origin', 'main')
        (self.project / '.env').write_text('X=1\n')
        with open(self.project / '.scrum.toml', 'a') as f: f.write('preview_env = [".env"]\n')
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        PID_FALSO, PUERTO_FALSO = 999999, 3199
        class ProcesoFalso:
            """Doble de Popen: existe al instante y nunca termina solo."""
            def __init__(self):
                self.pid = PID_FALSO
            def poll(self):
                return None
            def wait(self, timeout=None):
                return 0
        proceso = ProcesoFalso()
        import types
        from unittest.mock import MagicMock
        doble_popen = MagicMock()
        arrancados = set()
        def arranca(*args, **kwargs):
            argv = args[0]
            arrancados.add(int(argv[argv.index('--port') + 1]))
            return proceso
        doble_popen.side_effect = arranca
        doble_subprocess = types.SimpleNamespace(
            Popen=doble_popen, run=subprocess.run, DEVNULL=subprocess.DEVNULL,
            STDOUT=subprocess.STDOUT, TimeoutExpired=subprocess.TimeoutExpired)
        def oyentes(puerto):
            return {PID_FALSO} if puerto in arrancados else set()
        dobles = [patch.object(dw_preview, 'subprocess', doble_subprocess),
                  patch.object(dw_preview, '_responde', return_value=(200, '')),
                  patch.object(dw_preview, '_servidores_next', return_value=[]),
                  patch.object(dw_preview, '_puerto_libre',
                               side_effect=[PUERTO_FALSO, PUERTO_FALSO + 1]),
                  patch('preview_process.listeners', side_effect=oyentes),
                  patch('preview_process.loopback_listener', return_value=True),
                  patch('preview_process.alive', return_value=True),
                  patch('preview_process.identity',
                        return_value={'pid': PID_FALSO, 'started': 'Sat Nov  7 23:42:58 2026',
                                      'cwd': e['directory']})]
        for doble in dobles:
            doble.start()
        self.addCleanup(lambda: [doble.stop() for doble in dobles])
        result = dw_preview.preview(str(self.root), None, 1)
        self.assertEqual(result['accion'], 'arrancado')
        self.assertEqual(result['preview']['cwd'], e['directory'])
        self.assertEqual((result['preview']['pid'], result['preview']['port']),
                         (PID_FALSO, PUERTO_FALSO))
        self.assertEqual(result['estado_portada'], 200)
        self.assertTrue((Path(e['directory']) / '.env').is_symlink())
        argv, kwargs = (doble_popen.call_args_list[0][0][0],
                          doble_popen.call_args_list[0][1])
        self.assertEqual(argv[:5], ['npx', 'next', 'dev', '--hostname', '127.0.0.1'])
        self.assertEqual(argv[argv.index('--port') + 1], str(PUERTO_FALSO))
        self.assertEqual(kwargs['cwd'], e['directory'])
        again = dw_preview.preview(str(self.root), e['id'], None)
        self.assertEqual((again['accion'], again['port']), ('reutilizar', PUERTO_FALSO))
        # Sigue detectando: si lo registrado deja de estar vivo, reutilizar
        # falla en vez de devolverlo en verde falso.
        with patch('preview_process.alive', return_value=False):
            with self.assertRaisesRegex(ValueError, 'obsoleto'):
                dw_preview.preview(str(self.root), e['id'], None)
        # Sigue detectando: si el registro falla, el arranque falla (no registra
        # nada) y baja lo que arrancó.
        e2 = self.launch('T-2--PM-test--002')
        (Path(e2['directory']) / 'otro.txt').write_text('otro\n')
        (Path(e2['directory']) / 'test_otro.py').write_text(
            "import pathlib,unittest\nclass T(unittest.TestCase):\n"
            "    def test_existe(self):\n"
            "        self.assertTrue(pathlib.Path('otro.txt').is_file())\n")
        self.git('add', 'otro.txt', 'test_otro.py', repo=e2['directory'])
        self.git('commit', '-qm', 'Entrega del fixture', repo=e2['directory'])
        sha2 = self.git('rev-parse', 'HEAD', repo=e2['directory'])
        dw_entrega.deliver(str(self.root), e2['id'], sha2, e2['directory'])
        prs = {1: {'state': 'open', 'head': sha, 'branch': e['branch']},
               2: {'state': 'open', 'head': sha2, 'branch': e2['branch']}}
        with self._gh_con_prs(prs):
            self.register_pr(e2, sha2, pr=2)
            with patch.object(dw_preview, 'register_preview', side_effect=ValueError('registro roto')):
                with self.assertRaisesRegex(ValueError, 'preview no quedó listo: registro roto') as cm:
                    dw_preview.preview(str(self.root), e2['id'], None)
            self.assertIn('proceso bajado', str(cm.exception))
        self.assertEqual(doble_popen.call_count, 2)
        self.assertNotIn('preview', json.loads(dw_nucleo.receipt(str(self.root), e2['id']).read_text()))

    def test_preview_que_no_queda_listo_se_baja_y_no_registra(self):
        # PREVIEW-SIN-PROCESO: dobles de proceso y de portada en vez de
        # servidor real con espera por reloj. El 500 lo da `_responde`, el
        # arranque va a un Popen falso y `_servidores_next` es un doble
        # (lista vacía): el test no lee el contador real de la máquina, así
        # que otros suites con servidores vivos no lo tumban. No hay espera
        # real (`sleep` lleva tripwire) ni servidor real (tripwire en
        # `Popen`: solo git pasa; next/node/http revientan el test).
        import time
        import types
        from unittest.mock import MagicMock
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        PID_FALSO, PUERTO_FALSO = 999999, 3199
        class ProcesoFalso:
            """Doble de Popen: existe al instante y nunca termina solo."""
            def __init__(self):
                self.pid = PID_FALSO
            def poll(self):
                return None
            def wait(self, timeout=None):
                return 0
        proceso = ProcesoFalso()
        doble_popen = MagicMock()
        arrancado = []
        def arranca(*args, **kwargs):
            arrancado.append(True)
            return proceso
        doble_popen.side_effect = arranca
        doble_subprocess = types.SimpleNamespace(
            Popen=doble_popen, run=subprocess.run, DEVNULL=subprocess.DEVNULL,
            STDOUT=subprocess.STDOUT, TimeoutExpired=subprocess.TimeoutExpired)
        def oyentes(puerto):
            return {PID_FALSO} if arrancado else set()
        popen_real = subprocess.Popen
        def popen_solo_git(*args, **kwargs):
            # Tripwire: solo git (p. ej. `pr_watch` observa el PR con git)
            # puede lanzar procesos; un servidor (next/node/http) revienta.
            orden = args[0] if args else kwargs.get('args')
            texto = ' '.join(str(x) for x in orden) if isinstance(orden, (list, tuple)) else str(orden)
            if 'next' in texto or 'node' in texto or 'http.server' in texto or 'serve_forever' in texto:
                raise AssertionError(f'fuga: servidor real en test ({texto})')
            return popen_real(*args, **kwargs)
        inicio = time.monotonic()
        with patch.object(dw_preview, 'subprocess', doble_subprocess), \
                patch.object(dw_preview, '_responde', return_value=(500, '')), \
                patch.object(dw_preview, '_servidores_next', return_value=[]), \
                patch.object(dw_preview, '_puerto_libre', return_value=PUERTO_FALSO), \
                patch('preview_process.listeners', side_effect=oyentes), \
                patch('subprocess.Popen', side_effect=popen_solo_git), \
                patch('time.sleep',
                      side_effect=AssertionError('fuga: espera real en test')), \
                patch('os.killpg') as killpg:
            with self.assertRaisesRegex(ValueError, 'respondió 500; proceso bajado'):
                dw_preview.preview(str(self.root), None, 1, espera=20)
        duracion = time.monotonic() - inicio
        print(f'[preview-sin-proceso] 500 sin proceso en {duracion:.3f} s')
        self.assertLess(duracion, 5, 'el 500 doblado responde sin espera real')
        self.assertEqual(doble_popen.call_count, 1, 'el arranque pasa por el doble')
        argv = doble_popen.call_args_list[0][0][0]
        self.assertEqual(argv[:5], ['npx', 'next', 'dev', '--hostname', '127.0.0.1'])
        killpg.assert_called_once()
        self.assertEqual(killpg.call_args_list[0][0][0], PID_FALSO)
        self.assertNotIn('preview', json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text()))
        with patch.object(dw_preview, '_servidores_next', return_value=['1', '2', '3', '4', '5']):
            with self.assertRaisesRegex(ValueError, 'tope-servidores'):
                dw_preview.preview(str(self.root), e['id'], None)
        with patch.object(dw_preview, '_servidores_next', return_value=[]):
            with self.assertRaisesRegex(ValueError, 'PR #9: 0 entregas'):
                dw_preview.preview(str(self.root), None, 9)

    def auxiliar_servidor_arriba_y_falla(self):
        """Falla a propósito con un servidor con cwd en el temporal.

        TEST-PREVIEW-HUERFANO: simula un test de preview fallido o cortado
        (nadie baja el servidor que arrancó). No empieza con `test` para que
        discovery no lo corra: solo lo corre `test_fallido_...` por dentro.
        """
        e = self.launch()
        _HUERFANOS_SIMULADOS.append(subprocess.Popen(
            [sys.executable, '-c', 'import http.server as h;'
             'h.HTTPServer(("127.0.0.1", 0), h.SimpleHTTPRequestHandler).serve_forever()'],
            cwd=e['directory'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        # TEST-PREVIEW-HUERFANO rework: este auxiliar levanta un servidor
        # crudo con Popen, así que registra el mismo cleanup que `_npx_falso`.
        self.addCleanup(wake_nucleo.terminar_procesos_worktree, str(self.base))
        self.fail('falla a propósito: simula un test de preview cortado con el servidor arriba')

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

    def test_registrar_preview_rechaza_un_listener_publico(self):
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        observed = {'pid': 12799, 'cwd': e['directory']}
        with patch('preview_process.identity', return_value=observed), patch(
            'preview_process.listeners', return_value={12799}
        ), patch('preview_process.loopback_listener', return_value=False):
            with self.assertRaisesRegex(ValueError, 'solo en loopback'):
                dw_preview.register_preview(str(self.root), e['id'], 1, 12799, 3148, e['directory'], sha)

    def test_registrar_preview_reutiliza_inicio_legacy_sin_sobrescribir_otros_campos(self):
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        legacy = {'pid': 1234, 'started': 'sáb.  7 nov 23:42:58 2026', 'cwd': e['directory'], 'port': 3106, 'sha': sha}
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        data['preview'] = legacy; path.write_text(json.dumps(data))
        observed = {k: legacy[k] for k in ('pid', 'started', 'cwd')}
        observed['started'] = 'Sat Nov  7 23:42:58 2026'
        with patch('preview_process.identity', return_value=observed), patch('preview_process.listeners', return_value={1234}):
            result = dw_preview.register_preview(str(self.root), e['id'], 1, 1234, 3106, e['directory'], sha)
            self.assertEqual(result['preview'], legacy)
            self.assertEqual(json.loads(path.read_text())['preview'], legacy)
            before = path.read_bytes()
            with self.assertRaisesRegex(ValueError, 'no se sobrescribe'):
                dw_preview.register_preview(str(self.root), e['id'], 1, 1234, 3107, e['directory'], sha)
            self.assertEqual(path.read_bytes(), before)

    def test_preview_real_se_apaga_y_retira_worktree_adicional(self):
        import socket
        import time
        import preview_process
        e=self.launch();sha=self.commit(e)
        dw_entrega.deliver(str(self.root),e['id'],sha,e['directory']);self.integrate(e)
        extra=self.base/'preview'
        self.git('worktree','add','--detach',str(extra),sha)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
        proc=subprocess.Popen(['node','-e',f"require('http').createServer((q,r)=>r.end('ok')).listen({port},'127.0.0.1')"],cwd=extra,
                              stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        try:
            deadline=time.monotonic()+5
            while preview_process.listeners(port)!={proc.pid}:
                if time.monotonic()>deadline:self.fail('fixture HTTP no escucha')
                time.sleep(.02)
            self.register_pr(e, sha, pr=6)
            dw_preview.register_preview(str(self.root),e['id'],6,proc.pid,port,str(extra),sha)
            try:
                result=self.close(e)
            except ValueError as exc:
                if 'preview aún activo' not in str(exc):raise
                proc.wait(timeout=5)
                result=self.close(e)
            proc.wait(timeout=5)
            self.assertEqual(result['status'],'closed')
            self.assertEqual(preview_process.listeners(port),set())
            self.assertFalse(extra.exists())
            self.assertFalse(Path(e['directory']).exists())
        finally:
            if proc.poll() is None:proc.terminate();proc.wait(timeout=5)

    def listener(self, cwd, marca="next dev fixture"):
        import socket
        import time
        import preview_process
        with socket.socket() as sock:
            sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
        proc=subprocess.Popen(['node','-e',f"/* {marca} */ require('http').createServer((q,r)=>r.end('ok')).listen({port},'127.0.0.1')"],
                              cwd=cwd,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        self.addCleanup(lambda: proc.poll() is None and (proc.terminate(), proc.wait(timeout=5)))
        deadline=time.monotonic()+5
        while preview_process.listeners(port)!={proc.pid}:
            if time.monotonic()>deadline:self.fail('fixture HTTP no escucha')
            time.sleep(.02)
        return proc,port

    def test_detener_preview_de_otra_sesion_con_motivo_y_registro(self):
        """Dueño, 2026-11-12: dev, PM y PO pueden bajar servidores de otras sesiones con motivo;
        nunca el del checkout principal ni el preview de una entrega abierta."""
        import preview_process
        e=self.launch()
        extra=self.base/'prevPO'
        self.git('worktree','add','--detach',str(extra),'main')
        stop=lambda proc,port,motivo='libera cupo',por='dev-X': dw_preview.stop_preview(str(self.root),proc.pid,port,motivo,por)
        proc,port=self.listener(self.project)
        with self.assertRaisesRegex(ValueError,'checkout principal'):stop(proc,port)
        proc,port=self.listener(extra,marca='otro servidor')
        with self.assertRaisesRegex(ValueError,'servidor next'):stop(proc,port)
        proc,port=self.listener(extra)
        with self.assertRaisesRegex(ValueError,'--motivo'):stop(proc,port,motivo=' ')
        abierta=self.root/'.lanzar'/'X.delivery'
        abierta.write_text(json.dumps({'id':'X','status':'delivered','preview':{'pid':proc.pid}}))
        with self.assertRaisesRegex(ValueError,'se apaga con cerrar'):stop(proc,port)
        self.assertIsNone(proc.poll())
        abierta.unlink()
        for cwd in (extra, e['directory']):
            proc,port=self.listener(cwd)
            try:
                stop(proc,port,motivo=f'captura terminada en {Path(cwd).name}',por='PM-feed')
            except ValueError as exc:
                if 'preview aún activo' not in str(exc):raise
            proc.wait(timeout=5)
            self.assertEqual(preview_process.listeners(port),set())
        rows=[json.loads(l) for l in (self.root/'.servidores.log').read_text().splitlines()]
        self.assertEqual([r['por'] for r in rows],['PM-feed','PM-feed'])
        self.assertTrue(all(r['motivo'].startswith('captura terminada') and r['puerto'] for r in rows))

    def test_preview_con_commit_unico_no_se_retira(self):
        e=self.launch();sha=self.commit(e);self.deliver(e,sha);self.integrate(e)
        extra=self.base/'preview';self.git('worktree','add','--detach',str(extra),sha)
        (extra/'unico.txt').write_text('no integrado')
        self.git('add','unico.txt',repo=extra);self.git('commit','-qm','Preview único',repo=extra)
        unique=self.git('rev-parse','HEAD',repo=extra)
        path=dw_nucleo.receipt(str(self.root),e['id']);data=json.loads(path.read_text())
        data['preview']={'pid':123,'started':'original','cwd':str(extra),'port':3106,'sha':unique}
        path.write_text(json.dumps(data))
        with patch('preview_process.stop') as stop:
            with self.assertRaisesRegex(ValueError,'no está integrado'):self.close(e)
            stop.assert_not_called()
        self.assertTrue(extra.exists())
        self.assertTrue(Path(e['directory']).exists())

    def test_recibo_closed_reverifica_preview(self):
        e=self.launch();sha=self.commit(e);self.deliver(e,sha);self.integrate(e)
        self.close(e)
        path=dw_nucleo.receipt(str(self.root),e['id']);data=json.loads(path.read_text())
        data['preview']={'pid':123};path.write_text(json.dumps(data))
        with patch('preview_process.stop',side_effect=ValueError('preview aún activo')) as stop:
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


    # Rama por línea (dueño, 2026-11-10): repost fueron 5 PR en un día sobre los mismos archivos.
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

    def abrir_linea(self, name='repost'):
        return dw_lineas.open_line(str(self.root), name, 'PM-test', str(self.project))

    def entregar_en_linea(self, request, name='repost', text=None):
        e = self.launch(request, linea=name)
        sha = self.commit(e, text or request)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        return e, sha

    def test_linea_completa_un_pr_y_cierre_por_ascendencia(self):
        ln = self.abrir_linea()
        self.assertEqual(self.git('rev-parse', 'pm/repost'), self.git('rev-parse', 'main'))
        e1, t1 = self.entregar_en_linea('T-1--PM-test--001')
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
            self.register_pr(e, head, branch='pm/repost', linea=True)
            dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        # Dueño 2026-11-16: el PR de la línea entra por mergear, como todo lo demás (gh pr merge
        # queda bloqueado en la guarda).
        merges = []
        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.assertEqual(args[-3:], ('--merge', '--match-head-commit', head))
                self.git('merge', '-q', '--no-ff', '-m', 'Merge PR línea', 'pm/repost'); merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw_cierre, 'sync_main'):
            result = dw_cierre.mergear(str(self.root), None, 1, str(self.database))
        self.assertEqual(len(merges), 1)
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
        e = self.launch()
        dw_entrega.deliver(str(self.root), e['id'], self.commit(e), e['directory'])
        with self.assertRaisesRegex(ValueError, 'no se lanzó en una línea'):
            dw_lineas.integrate(str(self.root), e['id'], str(self.database))

    def test_registrar_pr_por_pedido_con_linea_rechaza_y_deriva_a_linea(self):
        """Candado línea obligatoria: el PR de un pedido con línea se registra por línea, no por pedido."""
        self.abrir_linea()
        e, _ = self.entregar_en_linea('T-1--PM-test--001')
        dw_lineas.integrate(str(self.root), e['id'], str(self.database))
        head = self.git('rev-parse', 'pm/repost')
        path = dw_nucleo.receipt(str(self.root), e['id']); before = path.read_bytes()
        with self.assertRaisesRegex(ValueError, r'registrar-pr .* --linea repost --pr 1 --sha'):
            dw_registro.register_pr(str(self.root), e['id'], 1, head)
        self.assertEqual(before, path.read_bytes())
        data = self.register_pr(e, head, branch='pm/repost', linea=True)
        self.assertEqual(data['pr_head'], head)

    def test_reubicar_con_linea_rechaza_y_deriva_a_integrar(self):
        """Candado línea obligatoria: un pedido de línea no se reubica; se integra y sincroniza."""
        self.abrir_linea()
        e, _ = self.entregar_en_linea('T-1--PM-test--001')
        with self.assertRaisesRegex(ValueError, r'integrar.*linea sincronizar'):
            self.reubicar(e)

    def test_pm_line_una_linea_por_pm(self):
        # Sin --linea, lanzar usa la línea del PM: la abre la primera vez y la reusa después.
        self.assertEqual(dw_lineas.pm_line(str(self.root), 'PM-test', str(self.project)), 'test')
        self.assertEqual(self.git('rev-parse', '--abbrev-ref', 'pm/test'), 'pm/test')
        self.assertEqual(dw_lineas.pm_line(str(self.root), 'PM-test', str(self.project)), 'test')
        self.abrir_linea('repost')
        with self.assertRaisesRegex(ValueError, 'varias líneas abiertas'):
            dw_lineas.pm_line(str(self.root), 'PM-test', str(self.project))

    def test_tope_de_la_linea(self):
        self.abrir_linea()
        e1, _ = self.entregar_en_linea('T-1--PM-test--001')
        e2, _ = self.entregar_en_linea('T-2--PM-test--002', text='otro')
        with patch.object(dw_lineas, 'TOPE_LINEA', 1):
            dw_lineas.integrate(str(self.root), e1['id'], str(self.database))
            with self.assertRaisesRegex(ValueError, 'tope de 1'):
                dw_lineas.integrate(str(self.root), e2['id'], str(self.database))

    def test_squash_de_la_linea_no_cierra_en_falso(self):
        self.abrir_linea()
        e, _ = self.entregar_en_linea('T-1--PM-test--001')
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
        import inbox
        crear = r'Créala tú, no se le pide al dueño: python3 .* wake --pm .* PM-nuevo --repo '
        with self.assertRaisesRegex(ValueError, crear):
            dw_lineas.open_line(str(self.root), 'nueva', 'PM-nuevo', str(self.project))
        prompt = self.base/'prompt.md'; prompt.write_text('TO: dev T-1\nhaz T-1\n')
        with self.assertRaisesRegex(ValueError, crear):  # lanzar sin --linea abre la línea del PM
            inbox.lanzar(str(self.root), 'PM-nuevo', 'T-1', str(prompt), project=str(self.project))
        self.assertFalse((self.root/'.lineas'/'nueva.json').exists())
        self.assertEqual(self.git('branch', '--list', 'pm/nueva', 'pm/nuevo'), '')

    def test_lanzar_con_linea_valida_dueno_y_la_guarda(self):
        import inbox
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

    def launch_legacy(self, request='T-9--PM-test--legada'):
        """Lanzamiento anterior al 2026-11-11: rama codex/dev/<pedido>, mismo directorio."""
        entry = {'id': request, 'project': str(self.project), 'ticket': 'T-9',
                 'pm': 'PM-test', 'session': 'ses_' + request}
        directory, _ = dw_nucleo._location(str(self.project), request)
        branch = f"codex/dev/{request}"
        base = self.git('rev-parse', 'refs/heads/main')
        Path(directory).parent.mkdir(parents=True, exist_ok=True)
        self.git('worktree', 'add', '-b', branch, directory, base)
        self.git('worktree', 'lock', '--reason', 'pedido pendiente de integración y gate', directory)
        entry.update(directory=directory, branch=branch, base=base,
                     gestion=str(self.root.parent))
        gd = dw_nucleo._gitdir(directory)
        assert gd is not None
        (gd / dw_nucleo.MARKER).write_text(json.dumps(
            {"id": entry["id"], "project": entry["project"], "branch": branch,
             "base": base, "gestion": entry["gestion"], "directory": directory},
            ensure_ascii=False, indent=2) + "\n")
        with (self.root/'.lanzar/log').open('a') as f:
            f.write(json.dumps(entry) + '\n')
        self.harness_estado.estados[entry['session']] = 'inactiva'
        return entry

    def test_legada_codex_dev_registra_cierra(self):
        """Candado 2026-11-27: codex/dev/ no es rama administrada; no se entrega."""
        e = self.launch_legacy()
        sha = self.commit(e)
        with self.assertRaisesRegex(ValueError, 'worktree administrado verificable'):
            dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.assertTrue(Path(e['directory']).exists())
        self.assertIn(e['branch'], self.git('branch', '--list'))

    def test_legada_codex_dev_se_descarta(self):
        """Candado 2026-11-27: codex/dev/ no se descarta por el cauce administrado."""
        e = self.launch_legacy('T-8--PM-test--legada')
        with self.assertRaisesRegex(ValueError, 'worktree administrado verificable'):
            dw_cierre.descartar(str(self.root), e['id'], 'reemplazada por D-2', str(self.database))
        self.assertTrue(Path(e['directory']).exists())
        self.assertIn(e['branch'], self.git('branch', '--list'))

    def test_line_requests_descartado_no_bloquea_cierre(self):
        """D-319: un recibo descartado con linea_integrada no cuenta como pendiente y no bloquea busy ni close_line."""
        ln = self.abrir_linea('repost')
        e1, _ = self.entregar_en_linea('T-1--PM-test--001')
        dw_lineas.integrate(str(self.root), e1['id'], str(self.database))
        e2 = self.launch('T-2--PM-test--002', linea='repost')
        sha2 = self.commit(e2, 'descartado')
        dw_entrega.deliver(str(self.root), e2['id'], sha2, e2['directory'])
        path2 = dw_nucleo.receipt(str(self.root), e2['id'])
        data2 = json.loads(path2.read_text())
        data2.update(status='descartado', linea_integrada=sha2, motivo='test D-319', linea='repost')
        path2.write_text(json.dumps(data2))
        pendientes = dw_lineas._line_requests(str(self.root), 'repost')
        self.assertEqual([d['id'] for d in pendientes], [e1['id']])
        busy = [d['id'] for d in dw_lineas._line_requests(str(self.root), 'repost') if d.get('linea_integrada')]
        self.assertEqual(busy, [e1['id']])
        import shutil
        shutil.rmtree(e2['directory'])
        self.register_pr(e1, self.git('rev-parse', 'pm/repost'), branch='pm/repost', linea=True)
        dw_preview.register_preview(str(self.root), e1['id'], 1, None, None, None, None)
        self.git('checkout', 'main')
        self.git('merge', '--no-ff', '-m', 'Merge PM line repost', 'pm/repost')
        result = dw_lineas.close_line(str(self.root), 'repost', self.git('rev-parse', 'main'), str(self.database))
        self.assertEqual(result['cerrados'], [e1['id']])
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e2['id']).read_text())['status'], 'descartado')

    def test_close_line_acepta_sha_ancestro_sin_suites(self):
        # M-154 (caso dream-f8): cerrar --linea X --sincronizar con un SHA
        # ancestro de main que contiene el merge cierra sin correr suites.
        self.abrir_linea('repost')
        e1, _ = self.entregar_en_linea('T-1--PM-test--001')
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


@salta_en_rapido
class GateDescartarTest(DevWorktreeFixture, unittest.TestCase):
    """Candados 2026-11-11: gate configurable por proyecto y descarte de no integradas."""

    def worktrees(self):
        return [line[9:] for line in self.git('worktree', 'list', '--porcelain').splitlines()
                if line.startswith('worktree ')]

    def con_gate(self, comando):
        with open(self.project/'.scrum.toml', 'a', encoding='utf-8') as f:
            f.write(f"gate = '{_junit_falso.comando()}; {comando}'\n")

    def test_gate_declarado_verde_cierra_sin_dejar_temporal(self):
        e = self.launch(); sha = self.commit(e)
        self.con_gate(f'test "$(git rev-parse HEAD)" = {sha}')
        self.deliver(e, sha); self.integrate(e)
        with patch.dict(os.environ, {'VERIFICAR_COMMIT_LOCK_DIR': str(self.base/'candado')}):
            result = self.close(e)
        self.assertEqual(result['status'], 'closed')
        self.assertEqual(self.worktrees(), [str(self.project)])
        self.assertFalse((self.base/'candado').exists())
        self.assertFalse((self.base/'gate.log').exists())

    def test_gate_declarado_rojo_ya_no_bloquea_el_cierre(self):
        # M-154: cerrar no corre suites; el gate declarado (aunque esté rojo)
        # ya corrió en registrar-pr y no se re-corre al cerrar.
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha); self.integrate(e)
        self.con_gate('exit 3')
        with patch.dict(os.environ, {'VERIFICAR_COMMIT_LOCK_DIR': str(self.base/'candado')}):
            result = self.close(e)
        self.assertEqual(result['status'], 'closed')
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'], self.git('branch', '--list'))
        self.assertFalse((self.base/'candado').exists())

    def test_cerrar_no_exige_gate_ni_script(self):
        # M-154: cerrar no corre suites; cierra aunque el gate ya no exista.
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha); self.integrate(e)
        (self.project/'scripts/verificar-commit.sh').unlink()
        result = self.close(e)
        self.assertEqual(result['status'], 'closed')
        self.assertFalse(Path(e['directory']).exists())

    def test_descartar_retira_y_marca_recibo_idempotente(self):
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha)
        result = dw_cierre.descartar(str(self.root), e['id'], 'reemplazada por D-2', str(self.database))
        self.assertEqual(result['status'], 'descartado')
        self.assertEqual(result['motivo'], 'reemplazada por D-2')
        self.assertTrue(result['fecha'])
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'], self.git('branch', '--list'))
        guardado = json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())
        self.assertEqual(guardado['status'], 'descartado')
        segundo = dw_cierre.descartar(str(self.root), e['id'], 'otro motivo', str(self.database))
        self.assertEqual(segundo, guardado)
        self.assertEqual(segundo['motivo'], 'reemplazada por D-2')

    def test_descartar_exige_motivo(self):
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha)
        with self.assertRaisesRegex(ValueError, 'motivo'):
            dw_cierre.descartar(str(self.root), e['id'], '   ', str(self.database))
        self.assertTrue(Path(e['directory']).exists())

    def test_descartar_integrada_pide_cerrar(self):
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha); self.integrate(e)
        with self.assertRaisesRegex(ValueError, 'usa cerrar'):
            dw_cierre.descartar(str(self.root), e['id'], 'ya entró', str(self.database))
        self.assertTrue(Path(e['directory']).exists())

    def test_descartar_retira_entrega_superada_aunque_su_commit_este_en_main(self):
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha); self.integrate(e)
        path = dw_nucleo.receipt(str(self.root), e['id'])
        path.write_text(json.dumps(dict(json.loads(path.read_text()), status='superseded', superseded_by='T-1--PM-test--002')))
        with self.assertRaisesRegex(ValueError, 'superada por T-1--PM-test--002.*descartar'):
            self.close(e)
        result = dw_cierre.descartar(str(self.root), e['id'], 'superada por el reintento', str(self.database))
        self.assertEqual((result['status'], result['superseded_by']), ('descartado', 'T-1--PM-test--002'))
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'], self.git('branch', '--list'))

    def test_descartar_apaga_preview_registrado(self):
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        data['preview'] = {'pid': 999999, 'started': 'x', 'cwd': e['directory'], 'port': 3106, 'sha': sha}
        path.write_text(json.dumps(data))
        with patch('preview_process.stop') as stop:
            result = dw_cierre.descartar(str(self.root), e['id'], 'no va', str(self.database))
            stop.assert_called_once_with(data['preview'])
        self.assertEqual(result['status'], 'descartado')
        self.assertFalse(Path(e['directory']).exists())


@salta_en_rapido
class PRRegistrationTest(unittest.TestCase):
    setUp = DevWorktreeFixture.setUp
    tearDown = DevWorktreeFixture.tearDown
    git = DevWorktreeFixture.git
    gh = DevWorktreeFixture.gh
    launch = DevWorktreeFixture.launch
    commit = DevWorktreeFixture.commit
    deliver = DevWorktreeFixture.deliver
    register_pr = DevWorktreeFixture.register_pr
    approve_head = DevWorktreeFixture.approve_head
    def test_cabeza_transplantada_se_rechaza_y_pide_reubicar(self):
        # Línea obligatoria: el transplante en rama paralela quedó prohibido (file-mode: el
        # cherry-pick con conflictos resueltos cambia el patch y la entrega queda viva para
        # siempre). El único camino sin línea es reubicar en el worktree del pedido.
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        (self.project/'resultado.txt').write_text('otro cambio en main\n')
        self.git('add', 'resultado.txt'); self.git('commit', '-qm', 'Cambio en main')
        failed = subprocess.run(['git', '-C', str(self.project), 'cherry-pick', sha], capture_output=True)
        self.assertNotEqual(failed.returncode, 0)  # add/add: el transplante exige resolver
        (self.project/'resultado.txt').write_text('otro cambio en main\nentrega\n')
        self.git('add', 'resultado.txt')
        self.git('-c', 'core.editor=true', 'cherry-pick', '--continue')
        head = self.git('rev-parse', 'HEAD')
        self.git('branch', 'revision-pm', head)
        self.assertNotEqual(head, sha)
        path = dw_nucleo.receipt(str(self.root), e['id']); before = path.read_bytes()
        with self.assertRaisesRegex(ValueError, 'no contiene la entrega.*reubícala con dev_worktree.py reubicar'):
            self.register_pr(e, head, branch='revision-pm')
        self.assertEqual(before, path.read_bytes())

    def test_avance_head_conserva_preview_su_sha_y_rechaza_preview_obsoleto(self):
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        preview = {'pid': 123, 'started': 'original', 'cwd': e['directory'], 'port': 3106, 'sha': sha}
        data.update(preview=preview, preview_current=True); path.write_text(json.dumps(data))
        newer = self.commit(e, 'revisión PM'); self.pr_sha = newer
        before = path.read_bytes()
        with self.assertRaisesRegex(ValueError, 'PM debe registrar-pr'):
            dw_preview.register_preview(str(self.root), e['id'], None, None, None, None, None)
        self.assertEqual(before, path.read_bytes())
        result = self.register_pr(e, newer)
        self.assertEqual(result['commit'], sha)
        self.assertEqual(result['pr_head'], newer)
        self.assertEqual(result['preview'], preview)
        self.assertFalse(result['preview_current'])
        before = path.read_bytes()
        with self.assertRaisesRegex(ValueError, 'preview obsoleto'):
            dw_preview.register_preview(str(self.root), e['id'], None, 123, 3106, e['directory'], sha)
        self.assertEqual(before, path.read_bytes())
        # Obsoleto (sha viejo): se puede limpiar para registrar el del head nuevo (M-538).
        self.assertIsNone(dw_preview.register_preview(str(self.root), e['id'], None, None, None, None, None)['preview'])

    def test_preview_con_proceso_muerto_se_reemplaza_y_uno_vivo_no(self):
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha); self.register_pr(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        data['preview'] = {'pid': 4321, 'started': 'Sat Nov  7 23:42:58 2026', 'cwd': e['directory'], 'port': 3106, 'sha': sha}
        path.write_text(json.dumps(data))
        vivo = {k: data['preview'][k] for k in ('pid', 'started', 'cwd')}
        with patch('preview_process.identity', return_value=vivo):
            with self.assertRaisesRegex(ValueError, 'vigente distinto; no se sobrescribe'):
                dw_preview.register_preview(str(self.root), e['id'], None, None, None, None, None)
        with patch('preview_process.identity', return_value=None):
            self.assertIsNone(dw_preview.register_preview(str(self.root), e['id'], None, None, None, None, None)['preview'])

    def test_un_pr_no_lo_registran_dos_pedidos_de_tickets_distintos(self):
        a = self.launch('T-1--PM-test--001'); sa = self.commit(a); self.deliver(a, sa)
        b = self.launch('T-2--PM-test--002'); sb = self.commit(b); dw_entrega.deliver(str(self.root), b['id'], sb, b['directory'])
        path = dw_nucleo.receipt(str(self.root), b['id']); before = path.read_bytes()
        with self.assertRaisesRegex(ValueError, f"PR #1 ya lo registra el pedido {a['id']}"):
            self.register_pr(b, sb)
        self.assertEqual(before, path.read_bytes())

    def test_pr_repo_base_sha_incorrectos_no_mutan_recibo(self):
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id']); before = path.read_bytes()
        with self.assertRaisesRegex(ValueError, 'PR distinto'):
            dw_registro.register_pr(str(self.root), e['id'], 2, sha)
        original = json.loads(self.gh(str(self.project), 'api', 'repos/owner/app/pulls/1'))
        for field, bad in [('number', 2), ('number', 1.0), ('base', 'invalid'),
                           ('head', {'sha': 'invalid', 'ref': 'branch', 'repo': {'full_name': 'owner/app'}}),
                           ('head', {'sha': sha, 'ref': '', 'repo': {'full_name': 'owner/app'}}), ('base', {'ref': 'dev', 'repo': {'full_name': 'owner/app'}}),
                           ('base', {'ref': 'main', 'repo': {'full_name': 'other/app'}}),
                           ('head', {'sha': sha, 'ref': 'other', 'repo': {'full_name': 'other/app'}})]:
            with self.subTest(field=field, bad=bad):
                answer = dict(original); answer[field] = bad
                with patch.object(pr_watch, '_gh', side_effect=lambda repo, *args: 'owner/app' if args[0] == 'repo' else json.dumps(answer)):
                    with self.assertRaises(ValueError):dw_registro.register_pr(str(self.root), e['id'], 1, sha)
                self.assertEqual(before, path.read_bytes())
        with patch.object(pr_watch, '_gh', return_value='other/app'):
            with self.assertRaisesRegex(ValueError, 'distinto de origin'):
                dw_registro.register_pr(str(self.root), e['id'], 1, sha)
        self.assertEqual(before, path.read_bytes())
        data = json.loads(path.read_text()); data['pr_repo'] = 'other/app'
        path.write_text(json.dumps(data)); wrong_repo = path.read_bytes()
        with self.assertRaisesRegex(ValueError, 'otro repositorio'):
            dw_registro.register_pr(str(self.root), e['id'], 1, sha)
        self.assertEqual(wrong_repo, path.read_bytes())
        path.write_bytes(before)
        self.pr_sha = e['base']
        with self.assertRaisesRegex(ValueError, 'head real'):
            dw_registro.register_pr(str(self.root), e['id'], 1, sha)
        with self.assertRaisesRegex(ValueError, 'head del PR no contiene la entrega'):
            dw_registro.register_pr(str(self.root), e['id'], 1, e['base'])
        self.assertEqual(before, path.read_bytes())

    def test_legacy_repara_rama_solo_desde_github_y_preserva_identidad_preview(self):
        e = self.launch(); sha = self.commit(e); self.deliver(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        preview = {'pid': 123, 'started': 'original', 'cwd': e['directory'], 'port': 3106, 'sha': sha}
        for key in ('pr_head', 'pr_repo', 'preview_current'):data.pop(key)
        data.update(preview=preview); path.write_text(json.dumps(data))
        self.pr_branch = 'rama-real-pm'
        before = path.read_bytes()
        with self.assertRaisesRegex(ValueError, 'rama indicada'):
            dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None, 'inventada')
        self.assertEqual(before, path.read_bytes())
        result = dw_registro.register_pr(str(self.root), e['id'], 1, sha)
        self.assertEqual(result['pr_branch'], 'rama-real-pm')
        self.assertEqual(result['preview'], preview)
        self.assertTrue(result['preview_current'])
        self.assertEqual(result['session'], e['session'])
        self.assertEqual(result['directory'], e['directory'])

    def test_legacy_preview_vincula_pr_observado_y_sin_registro_no_infiere(self):
        e = self.launch(); sha = self.commit(e)
        dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        with self.assertRaisesRegex(ValueError, 'PM debe registrar-pr'):
            dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        data.update(pr=1, pr_branch=e['branch']); path.write_text(json.dumps(data))
        self.pr_sha, self.pr_branch = sha, 'rama-real'
        result = dw_preview.register_preview(str(self.root), e['id'], None, None, None, None, None)
        self.assertEqual(result['pr_branch'], 'rama-real')
        self.assertEqual(result['pr_head'], sha)
        self.assertIsNone(result['preview'])


@salta_en_rapido
class SoloLecturaTest(unittest.TestCase):
    """`cerrar --sin-merge`: la Lane sale de STATUS.md; sin fila única o con otra Lane, falla y no toca nada."""
    setUp, tearDown = DevWorktreeFixture.setUp, DevWorktreeFixture.tearDown
    gh, git, launch, commit = DevWorktreeFixture.gh, DevWorktreeFixture.git, DevWorktreeFixture.launch, DevWorktreeFixture.commit

    def status(self, lane):
        epic = self.root.parent / 'epic-x'
        epic.mkdir(exist_ok=True)
        (epic / 'STATUS.md').write_text('| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n|---|---|---|---|---|---|---|\n'
                                        + (f'| T-1 mapeo | {lane} | — | in progress | dev | — | 2026-11-17 |\n' if lane else ''))

    def reporte(self):
        path = self.root.parent / 'epic-x' / 'T-1-reporte.md'
        path.write_text('# T-1\n\n| archivo | fila |\n')
        return str(path)

    def cerrar(self, entry):
        return dw_cierre.close_sin_merge(str(self.root), entry['id'], self.reporte(), str(self.database))

    def vivo(self, entry):
        return Path(entry['directory']).exists() and entry['branch'] in self.git('branch', '--list')

    def test_retira_worktree_y_rama_sin_merge_y_es_idempotente(self):
        self.status('solo lectura')
        e = self.launch()
        main = self.git('rev-parse', 'main')
        data = self.cerrar(e)
        self.assertEqual((data['status'], data['sin_merge']), ('closed', True))
        self.assertFalse(Path(e['directory']).exists())
        self.assertNotIn(e['branch'], self.git('branch', '--list'))
        self.assertEqual(self.git('rev-parse', 'main'), main)
        self.assertEqual(self.cerrar(e), data)
        self.assertEqual(json.loads(dw_nucleo.receipt(str(self.root), e['id']).read_text())['status'], 'closed')

    def test_sin_fila_o_con_otra_lane_falla_explicito_y_no_toca_nada(self):
        e = self.launch()
        for lane in (None, 'dev', 'solo lectura extendida'):
            self.status(lane)
            with self.assertRaisesRegex(ValueError, 'no adivina'):
                self.cerrar(e)
            self.assertTrue(self.vivo(e))
        self.assertFalse(dw_nucleo.receipt(str(self.root), e['id']).exists())

    def test_rama_con_cambios_o_reporte_fuera_de_gestion_no_se_cierra(self):
        self.status('Solo-lectura')
        e = self.launch()
        afuera = self.base / 'reporte.md'
        afuera.write_text('x\n')
        with self.assertRaisesRegex(ValueError, 'dentro de la carpeta de gestión'):
            dw_cierre.close_sin_merge(str(self.root), e['id'], str(afuera), str(self.database))
        self.commit(e)
        with self.assertRaisesRegex(ValueError, 'no deja commits'):
            self.cerrar(e)
        self.assertTrue(self.vivo(e))

    def test_cli_cerrar_exige_integrado_o_sin_merge_con_reporte(self):
        self.status('solo lectura')
        e = self.launch()
        base = ['cerrar', str(self.root), '--pedido', e['id']]
        with patch.object(dw_cierre, 'close_sin_merge', return_value={}) as sin_merge:
            for args in ([], ['--sin-merge'], ['--sin-merge', '--reporte', 'r.md', '--integrado', 'x']):
                with self.assertRaises(SystemExit) as salida:
                    dw.main(base + args)
                self.assertEqual(salida.exception.code, 2)
            self.assertEqual(dw.main(base + ['--sin-merge', '--reporte', 'r.md']), 0)
            sin_merge.assert_called_once()


@salta_en_rapido
class LineaRevertTest(unittest.TestCase):
    """Candados LINEA-REVERT: cerrar sin merge o descartar revierte la integra en la línea."""
    setUp, tearDown = DevWorktreeFixture.setUp, DevWorktreeFixture.tearDown
    gh, git, launch, commit = DevWorktreeFixture.gh, DevWorktreeFixture.git, DevWorktreeFixture.launch, DevWorktreeFixture.commit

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
        self.status('solo lectura')
        ln = self.abrir_linea()
        e, _ = self.entregar_en_linea('T-1--PM-test--001')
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
        self.status('solo lectura')
        ln = self.abrir_linea()
        e1, _ = self.entregar_en_linea('T-1--PM-test--001')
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
        self.status('solo lectura')
        ln = self.abrir_linea()
        e1, _ = self.entregar_en_linea('T-1--PM-test--001', text='uno')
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
        self.status('solo lectura')
        self.abrir_linea()
        e, _ = self.entregar_en_linea('T-1--PM-test--001')
        dw_lineas.integrate(str(self.root), e['id'], str(self.database))
        self.assertNotEqual(self.git('diff', 'main', 'pm/repost'), '')
        entry = dw_nucleo._entry(str(self.root), e['id'])
        dw_lineas._revertir_integra(str(self.root), entry, 'en pausa')
        self.assertEqual(self.git('diff', 'main', 'pm/repost'), '')
        data = dw_lineas.integrate(str(self.root), e['id'], str(self.database))
        self.assertIn('Reintegra', self.git('log', '--format=%s', '-n', '1', 'pm/repost'))
        self.assertNotEqual(self.git('diff', 'main', 'pm/repost'), '')
        self.assertEqual(data['linea_integrada'], self.git('rev-parse', 'pm/repost'))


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


# ---------------------------------------------------------------------------
# Paralelismo del módulo (decisión del dueño M-2874): 4 procesos aislados.
# La plantilla de R1 sigue vigente: cada hijo hereda _BASE/_PLANTILLA en None
# y construye la suya propia la primera vez que un test la pide (fork copia los
# globales, no los comparte).
# ---------------------------------------------------------------------------
import time as _tiempo

_TESTS = Path(__file__).resolve().parent
_SCRIPTS = _TESTS.parent
_TOPE_WORKER_S = 300
_N_PROCESOS = 4
# Candado nuevo de no-choque de puertos: cada proceso usa un cuarto de 3100-3199.
# dw_preview._puerto_libre se parchea SOLO en el hijo (fork), así dos procesos
# que corren tests de preview a la vez nunca compiten por el mismo puerto.
_RANGOS_PUERTOS = tuple((3100 + i * 25, 3124 + i * 25) for i in range(_N_PROCESOS))

# R3: la marca de "ya estamos dentro del paralelismo" tiene que sobrevivir a los
# gates anidados. `dw_gate._correr_en_temporal` reconstruye el entorno del hijo
# con ENTORNO_SUITE (PATH, HOME, TMPDIR, TMP, TEMP, LANG, LC_ALL, LC_CTYPE): un
# `os.environ` propio como DW_PARALELO_ACTIVO NO llega. Sin marca, el discover
# del gate anidado vuelve a llamar a load_tests, abre otro Pool desde un proceso
# ya forkeado y los semáforos/pipes de multiprocessing se interbloquean. PATH sí
# viaja: un componente inofensivo (directorio inexistente, no sombrea binarios)
# basta para que el nieto sepa que ya hay un padre paralelo y no re-arranque.
_MARCA_PARALELO = 'dw-paralelo-activo'


def _ya_es_paralelo():
    return (os.environ.get('DW_PARALELO_ACTIVO') == '1'
            or _MARCA_PARALELO in os.environ.get('PATH', '').split(os.pathsep))


class _ResultColector(unittest.TestResult):
    """TestResult del hijo: guarda eventos serializables para el padre."""

    def __init__(self):
        super().__init__()
        self.eventos = []

    def startTest(self, test):
        super().startTest(test)
        self.eventos.append(('start', test.id(), _tiempo.perf_counter()))

    def stopTest(self, test):
        super().stopTest(test)
        self.eventos.append(('stop', test.id(), _tiempo.perf_counter()))

    def addSuccess(self, test):
        super().addSuccess(test)
        self.eventos.append(('success', test.id()))

    def addFailure(self, test, err):
        super().addFailure(test, err)
        self.eventos.append(('failure', test.id(), self.failures[-1][1]))

    def addError(self, test, err):
        super().addError(test, err)
        self.eventos.append(('error', test.id(), self.errors[-1][1]))

    def addSkip(self, test, reason):
        super().addSkip(test, reason)
        self.eventos.append(('skip', test.id(), reason))

    def addExpectedFailure(self, test, err):
        super().addExpectedFailure(test, err)
        self.eventos.append(('expected-failure', test.id(), self.expectedFailures[-1][1]))

    def addUnexpectedSuccess(self, test):
        super().addUnexpectedSuccess(test)
        self.eventos.append(('unexpected-success', test.id()))


class _TestId:
    """TestCase mínimo para reconstruir los eventos en el resultado del padre."""

    def __init__(self, test_id):
        self._id = test_id

    def id(self):
        return self._id

    def shortDescription(self):
        return None

    def __str__(self):
        return self._id


# MEDIR-PROCESOS/G3: el mismo objeto por id para que el adapter de JUnit
# (`_Resultado._inicio[test]`) asocie `start` con `addSuccess` del caso, y las
# duraciones reales que el hijo ya mide con perf_counter.
_CASOS_REPRODUCIDOS = {}
_DURACIONES_REPRODUCIDAS = {}


def _duraciones_eventos(eventos):
    """{id: segundos} del par `start`/`stop` con perf_counter que emite el hijo."""
    inicios, duraciones = {}, {}
    for evento in eventos:
        if evento[0] == 'start':
            inicios[evento[1]] = evento[2]
        elif evento[0] == 'stop' and evento[1] in inicios:
            duraciones[evento[1]] = max(0.0, evento[2] - inicios[evento[1]])
    return duraciones


def _reproducir(result, evento):
    tipo = evento[0]
    caso = _CASOS_REPRODUCIDOS.setdefault(evento[1], _TestId(evento[1]))
    if tipo == 'start':
        result.startTest(caso)
        seg = _DURACIONES_REPRODUCIDAS.get(evento[1])
        if seg is not None and hasattr(result, '_inicio'):
            # El adapter calcula `time.monotonic() - _inicio[test]` al cerrar el
            # caso. Anclamos `_inicio` al reloj del padre para que esa resta dé
            # la duración real que midió el hijo, no el ~0 s del replay en lote.
            result._inicio[caso] = _tiempo.monotonic() - seg
        if hasattr(result, '_startTime'):
            result._startTime = evento[2]
    elif tipo == 'stop':
        result.stopTest(caso)
    elif tipo == 'success':
        result.addSuccess(caso)
    elif tipo == 'failure':
        result.failures.append((caso, evento[2]))
    elif tipo == 'error':
        result.errors.append((caso, evento[2]))
    elif tipo == 'skip':
        result.skipped.append((caso, evento[2]))
    elif tipo == 'expected-failure':
        result.expectedFailures.append((caso, evento[2]))
    elif tipo == 'unexpected-success':
        result.unexpectedSuccesses.append(caso)


def _correr_grupo(indice, casos):
    """Un worker: candado, semáforo y rango de puertos propios; corre sus casos.

    Corre en un intérprete nuevo (no un fork de un Pool): no hereda semáforos ni
    pipes de multiprocessing, que era el interbloqueo de R2/R3 bajo el gate.
    """
    candado = tempfile.mkdtemp(prefix=f'dw-gate-lock-{indice}-')
    os.environ['VERIFICAR_COMMIT_LOCK_DIR'] = candado
    # Los gates anidados reconstruyen su entorno con ENTORNO_SUITE: un centinela
    # en os.environ se pierde. La marca va en PATH, que sí se hereda, para que su
    # discover no vuelva a paralelizar.
    os.environ['DW_PARALELO_ACTIVO'] = '1'
    os.environ['PATH'] = os.environ.get('PATH', '') + os.pathsep + _MARCA_PARALELO
    desde, hasta = _RANGOS_PUERTOS[indice]
    original = dw_preview._puerto_libre

    def _puerto_libre_local():
        return original(desde, hasta)

    dw_preview._puerto_libre = _puerto_libre_local
    suite = unittest.TestSuite([globals()[clase](metodo) for clase, metodo in casos])
    resultado = _ResultColector()
    try:
        suite.run(resultado)
    finally:
        shutil.rmtree(candado, True)  # el worker sale sin dejar su temporal
    return resultado.eventos


_BOOTSTRAP = r'''
import json, sys
sys.path.insert(0, sys.argv[1])
sys.path.insert(0, sys.argv[2])
import test_dev_worktree as modulo
with open(sys.argv[3], encoding='utf-8') as f:
    datos = json.load(f)
with open(sys.argv[4], 'w', encoding='utf-8') as f:
    json.dump(modulo._correr_grupo(datos['indice'], datos['casos']), f)
'''


class _SuiteParalela(unittest.TestSuite):
    """Reparte los casos entre 4 intérpretes nuevos y rejoinea sus eventos.

    Sin `multiprocessing.Pool`: sus workers se forkean con los hilos del Pool ya
    vivos y heredan semáforos tomados, lo que interbloquea el gate completo
    (hijos en `S` con CPU congelada). Un `subprocess` por grupo arranca limpio y
    el resultado viaja por un archivo JSON; no hay nada compartido que esperar.
    """

    def __init__(self, casos):
        super().__init__()
        self._casos = casos

    def countTestCases(self):
        return len(self._casos)

    def run(self, result, debug=False):
        grupos = [[] for _ in range(_N_PROCESOS)]
        for i, caso in enumerate(self._casos):
            grupos[i % _N_PROCESOS].append(caso)
        with tempfile.TemporaryDirectory(prefix='dw-paralelo-') as temporal:
            base = Path(temporal)
            trabajos = []
            for indice, grupo in enumerate(grupos):
                entrada = base / f'entrada-{indice}.json'
                salida = base / f'salida-{indice}.json'
                registro = base / f'worker-{indice}.log'
                entrada.write_text(json.dumps({'indice': indice, 'casos': grupo}), encoding='utf-8')
                with registro.open('wb') as volcado:
                    proc = subprocess.Popen(
                        [sys.executable, '-c', _BOOTSTRAP, str(_SCRIPTS), str(_TESTS),
                         str(entrada), str(salida)],
                        cwd=str(_SCRIPTS.parent), stdout=volcado, stderr=subprocess.STDOUT)
                trabajos.append((indice, proc, salida, registro))
            for indice, proc, salida, registro in trabajos:
                try:
                    codigo = proc.wait(timeout=_TOPE_WORKER_S)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                    raise AssertionError(f'worker {indice} colgado; ver {registro}') from None
                if codigo != 0 or not salida.exists():
                    raise AssertionError(f'worker {indice} falló ({codigo}); ver {registro}')
                eventos = json.loads(salida.read_text(encoding='utf-8'))
                _DURACIONES_REPRODUCIDAS.update(_duraciones_eventos(eventos))
                for evento in eventos:
                    _reproducir(result, evento)
        return result


def load_tests(loader, tests, pattern):
    """Protocolo unittest: reparte los casos del módulo en 4 procesos aislados."""
    if _ya_es_paralelo():
        # Ya hay un padre paralelo (este hijo, o un gate anidado que heredó la
        # marca por PATH). Abrir otro Pool aquí es el interbloqueo de R2.
        return tests
    casos = []

    def aplanar(suite):
        for item in suite:
            if isinstance(item, unittest.TestSuite):
                aplanar(item)
            else:
                casos.append((type(item).__name__, item._testMethodName))

    aplanar(tests)
    return _SuiteParalela(casos)


class ReproducirDuracionJUnitTest(unittest.TestCase):
    """Candado 2 de MEDIR-PROCESOS: el JUnit hereda el perf_counter del hijo."""

    def test_las_filas_de_test_dev_worktree_duran_mas_que_cero(self):
        import io
        import xml.etree.ElementTree as ET
        raiz = str(_SCRIPTS.parent)
        if raiz not in sys.path:
            sys.path.insert(0, raiz)
        from adapters.gate import python_unittest as adaptador

        id_caso = ('test_dev_worktree.ReproducirDuracionJUnitTest.'
                   'test_las_filas_de_test_dev_worktree_duran_mas_que_cero')
        eventos = [('start', id_caso, 100.0), ('success', id_caso),
                   ('stop', id_caso, 100.25)]
        duraciones = _duraciones_eventos(eventos)
        self.assertEqual(duraciones, {id_caso: 0.25})
        resultado = adaptador._Resultado(io.StringIO(), False, 0)
        with patch.dict(_DURACIONES_REPRODUCIDAS, duraciones, clear=True):
            for evento in eventos:
                _reproducir(resultado, evento)
        with tempfile.TemporaryDirectory(prefix='dw-junit-duracion-') as temporal:
            junit = Path(temporal) / 'junit.xml'
            resultado.escribir(str(junit))
            casos = list(ET.parse(junit).iter('testcase'))
        self.assertEqual(len(casos), 1)
        self.assertEqual(casos[0].get('name'),
                         'test_las_filas_de_test_dev_worktree_duran_mas_que_cero')
        self.assertGreaterEqual(float(casos[0].get('time')), 0.2)
