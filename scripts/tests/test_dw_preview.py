"""Split del fixture de dev_worktree: módulo preview. Tests movidos con texto idéntico."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw_fixture import (DevWorktreeFixture, DevWorktreeHelpers, HarnessEstadoFixture, Path, _BASE, _FIXTURE_TEMPS, _HUERFANOS_SIMULADOS, _PLANTILLA, _PLANTILLAS, _congelar_prefijo, _construir_base, _fixture_base, _junit_falso, _parchear, _restaurar_copia, dw, dw_cierre, dw_entrega, dw_gate, dw_lineas, dw_nucleo, dw_preview, dw_registro, gate_cola, harness, inbox, install, integracion, json, os, patch, pr_watch, repo_base, salta_en_rapido, shutil, subprocess, sys, tempfile, unittest, wake_nucleo, worktree_fixture)  # noqa: F401 -- dobles y fixtures en una sola copia
from worktree import preview as dw_preview  # noqa: F401 -- ancla de la selección incremental
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

@salta_en_rapido
class DevWorktreePreviewTest(DevWorktreeFixture, DevWorktreeHelpers, unittest.TestCase):
    def test_preparar_preview_valida_recibo_head_directorio_y_puerto(self):
        e, sha = self.prefijo_entregado()
        self.register_pr(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id'])
        before = path.read_bytes()
        with patch("worktree.preview_process.listeners", return_value=set()):
            result = dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, None, sha)
            self.assertEqual((result['accion'], result['sha'], result['host']), ('arrancar', sha, '127.0.0.1'))
            with self.assertRaisesRegex(ValueError, 'SHA distinto'):
                dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, None, e['base'])
            with self.assertRaisesRegex(ValueError, 'repositorio y SHA'):
                dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, self.project, sha)
        with patch("worktree.preview_process.listeners", return_value={12799}):
            with self.assertRaisesRegex(ValueError, 'puerto solicitado'):
                dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, None, sha)
        self.pr_state = 'closed'
        with self.assertRaisesRegex(ValueError, 'ya no está abierto'):
            dw_preview.prepare_preview(str(self.root), e['id'], 1, 3148, None, sha)
        self.assertEqual(path.read_bytes(), before)

    def test_preparar_preview_reutiliza_proceso_registrado_sin_abrir_otro_puerto(self):
        e, sha = self.prefijo_entregado()
        self.register_pr(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id'])
        data = json.loads(path.read_text())
        data['preview'] = {'pid': 12799, 'cwd': e['directory'], 'port': 3148, 'sha': sha}
        path.write_text(json.dumps(data))
        with patch("worktree.preview_process.alive", return_value=True), patch(
            "worktree.preview_process.listeners", return_value={12799}
        ), patch("worktree.preview_process.loopback_listener", return_value=True):
            result = dw_preview.prepare_preview(str(self.root), e['id'], 1, 3150, None, None)
        self.assertEqual((result['accion'], result['port']), ('reutilizar', 3148))
        with patch("worktree.preview_process.alive", return_value=False):
            with self.assertRaisesRegex(ValueError, 'registrado obsoleto'):
                dw_preview.prepare_preview(str(self.root), e['id'], 1, 3150, None, None)

    def test_preview_en_un_comando_arranca_registra_y_reutiliza(self):
        # PREVIEW-TEST-FLAKY: doble de proceso y de portada en vez de servidor
        # real con espera por reloj. Con carga, el arranque real superaba el
        # tope del preview y el gate daba ERROR sin que el diff tocara el
        # preview. El doble responde en la primera pasada del bucle: el test
        # no hace ninguna espera real por reloj.
        with open(self.project / '.gitignore', 'a') as f: f.write('.env\n')
        self.git('commit', '-qam', '.env ignorado'); self.git('push', '-q', 'origin', 'main')
        (self.project / '.env').write_text('X=1\n')
        with open(config_local(self.project), 'a') as f: f.write('preview_env = [".env"]\n')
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
                  patch("worktree.preview_process.listeners", side_effect=oyentes),
                  patch("worktree.preview_process.loopback_listener", return_value=True),
                  patch("worktree.preview_process.alive", return_value=True),
                  patch("worktree.preview_process.identity",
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
        with patch("worktree.preview_process.alive", return_value=False):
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
        e, sha = self.prefijo_entregado()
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
        with patch.object(dw_preview, 'subprocess', doble_subprocess), \
                patch.object(dw_preview, '_responde', return_value=(500, '')), \
                patch.object(dw_preview, '_servidores_next', return_value=[]), \
                patch.object(dw_preview, '_puerto_libre', return_value=PUERTO_FALSO), \
                patch("worktree.preview_process.listeners", side_effect=oyentes), \
                patch('subprocess.Popen', side_effect=popen_solo_git), \
                patch('time.sleep',
                      side_effect=AssertionError('fuga: espera real en test')), \
                patch('os.killpg') as killpg:
            with self.assertRaisesRegex(ValueError, 'respondió 500; proceso bajado'):
                dw_preview.preview(str(self.root), None, 1, espera=20)
        # Sin reloj: el doble de `time.sleep` revienta cualquier espera real y
        # el trabajo se cuenta en arranques (uno, por el doble de Popen).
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

    def test_registrar_preview_rechaza_un_listener_publico(self):
        e, sha = self.prefijo_entregado()
        self.register_pr(e, sha)
        observed = {'pid': 12799, 'cwd': e['directory']}
        with patch("worktree.preview_process.identity", return_value=observed), patch(
            "worktree.preview_process.listeners", return_value={12799}
        ), patch("worktree.preview_process.loopback_listener", return_value=False):
            with self.assertRaisesRegex(ValueError, 'solo en loopback'):
                dw_preview.register_preview(str(self.root), e['id'], 1, 12799, 3148, e['directory'], sha)

    def test_registrar_preview_reutiliza_inicio_legacy_sin_sobrescribir_otros_campos(self):
        e, sha = self.prefijo_entregado()
        self.register_pr(e, sha)
        legacy = {'pid': 1234, 'started': 'sáb.  7 nov 23:42:58 2026', 'cwd': e['directory'], 'port': 3106, 'sha': sha}
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        data['preview'] = legacy; path.write_text(json.dumps(data))
        observed = {k: legacy[k] for k in ('pid', 'started', 'cwd')}
        observed['started'] = 'Sat Nov  7 23:42:58 2026'
        with patch("worktree.preview_process.identity", return_value=observed), patch("worktree.preview_process.listeners", return_value={1234}):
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
        import worktree.preview_process as preview_process
        e, sha = self.prefijo_entregado()
        self.register_pr(e, sha, pr=6)  # registrar antes de integrar: la base del PR es el main inicial
        self.integrate(e)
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

    def test_detener_preview_de_otra_sesion_con_motivo_y_registro(self):
        """Dueño, 2026-11-12: dev, PM y PO pueden bajar servidores de otras sesiones con motivo;
        nunca el del checkout principal ni el preview de una entrega abierta."""
        import worktree.preview_process as preview_process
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
    prefijo = DevWorktreeFixture.prefijo
    prefijo_entregado = DevWorktreeFixture.prefijo_entregado
    prefijo_registrado = DevWorktreeFixture.prefijo_registrado
    def test_cabeza_transplantada_se_rechaza_y_pide_reubicar(self):
        # Línea obligatoria: el transplante en rama paralela quedó prohibido (file-mode: el
        # cherry-pick con conflictos resueltos cambia el patch y la entrega queda viva para
        # siempre). El único camino sin línea es reubicar en el worktree del pedido.
        e, sha = self.prefijo_entregado()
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
        e, sha = self.prefijo_registrado()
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
        e, sha = self.prefijo_registrado(); self.register_pr(e, sha)
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        data['preview'] = {'pid': 4321, 'started': 'Sat Nov  7 23:42:58 2026', 'cwd': e['directory'], 'port': 3106, 'sha': sha}
        path.write_text(json.dumps(data))
        vivo = {k: data['preview'][k] for k in ('pid', 'started', 'cwd')}
        with patch("worktree.preview_process.identity", return_value=vivo):
            with self.assertRaisesRegex(ValueError, 'vigente distinto; no se sobrescribe'):
                dw_preview.register_preview(str(self.root), e['id'], None, None, None, None, None)
        with patch("worktree.preview_process.identity", return_value=None):
            self.assertIsNone(dw_preview.register_preview(str(self.root), e['id'], None, None, None, None, None)['preview'])

    def test_un_pr_no_lo_registran_dos_pedidos_de_tickets_distintos(self):
        a, sa = self.prefijo_registrado()
        b = self.launch('T-2--PM-test--002'); sb = self.commit(b); dw_entrega.deliver(str(self.root), b['id'], sb, b['directory'])
        path = dw_nucleo.receipt(str(self.root), b['id']); before = path.read_bytes()
        with self.assertRaisesRegex(ValueError, f"PR #1 ya lo registra el pedido {a['id']}"):
            self.register_pr(b, sb)
        self.assertEqual(before, path.read_bytes())

    def test_pr_repo_base_sha_incorrectos_no_mutan_recibo(self):
        e, sha = self.prefijo_registrado()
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
        e, sha = self.prefijo_registrado()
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
        e, sha = self.prefijo_entregado()
        with self.assertRaisesRegex(ValueError, 'PM debe registrar-pr'):
            dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        path = dw_nucleo.receipt(str(self.root), e['id']); data = json.loads(path.read_text())
        data.update(pr=1, pr_branch=e['branch']); path.write_text(json.dumps(data))
        self.pr_sha, self.pr_branch = sha, 'rama-real'
        result = dw_preview.register_preview(str(self.root), e['id'], None, None, None, None, None)
        self.assertEqual(result['pr_branch'], 'rama-real')
        self.assertEqual(result['pr_head'], sha)
        self.assertIsNone(result['preview'])
