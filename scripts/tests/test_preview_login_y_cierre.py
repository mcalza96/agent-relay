"""PREVIEW-LOGIN-Y-CIERRE: candados del preview con login y de su cierre.

Unitarios con dobles: ni git, ni next, ni señales reales (protocolo de tests).
"""
import json
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import MagicMock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))
from dw import preview as dw_preview
import preview_process as pp

SHA = 'a' * 40
PID = 4242
PUERTO = 3199
GRUPO = 9001


class _Temporal(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix='preview-login-y-cierre-'))
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)


class PortadaConLoginTest(_Temporal):
    """Candado 1: portada 307 -> /login con /login 200 deja el preview listo."""

    def _armar(self, respuestas):
        self.root = self.tmp / 'inbox'
        self.root.mkdir()
        (self.root / '.lanzar').mkdir()
        self.recibo = self.root / '.lanzar' / 'REQ.delivery'
        self.recibo.write_text(json.dumps({'pr': 1, 'pr_head': SHA}))
        self.wt = self.tmp / 'wt'
        self.wt.mkdir()
        self.proceso = MagicMock()
        self.proceso.pid = PID
        self.proceso.poll.return_value = None
        self.proceso.wait.return_value = 0
        self.registrar = MagicMock(return_value={'pr_head': SHA})
        self.responde = MagicMock(side_effect=respuestas)
        self.killpg = MagicMock()
        self.oyentes = 0

        def listeners(puerto):
            self.oyentes += 1
            return set() if self.oyentes == 1 else {PID}

        doble_subprocess = SimpleNamespace(
            Popen=MagicMock(return_value=self.proceso), run=subprocess.run,
            DEVNULL=subprocess.DEVNULL, STDOUT=subprocess.STDOUT,
            TimeoutExpired=subprocess.TimeoutExpired)
        parches = [
            patch.object(dw_preview, '_entry', return_value={'project': str(self.tmp), 'directory': str(self.wt)}),
            patch.object(dw_preview, 'receipt', return_value=self.recibo),
            patch.object(dw_preview, '_preview_pr', return_value={'pr': 1, 'pr_head': SHA, 'pr_branch': 'b'}),
            patch.object(dw_preview, '_commit', return_value=SHA),
            patch.object(dw_preview, '_preview_directory',
                         side_effect=lambda _entry, directory, _commit: directory),
            patch.object(dw_preview, '_directorio_preview', return_value=str(self.wt)),
            patch.object(dw_preview, 'register_preview', self.registrar),
            patch.object(dw_preview, '_servidores_next', return_value=[]),
            patch.object(dw_preview, '_puerto_libre', return_value=PUERTO),
            patch.object(dw_preview, '_responde', self.responde),
            patch.object(dw_preview, 'os', SimpleNamespace(killpg=self.killpg)),
            patch.object(dw_preview, 'subprocess', doble_subprocess),
            patch.object(pp, 'listeners', side_effect=listeners),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def test_login_200_registra_y_devuelve_estado_y_url_de_la_ruta(self):
        self._armar([(307, '/login'), (200, '')])
        resultado = dw_preview.preview(str(self.root), 'REQ', 1)
        self.assertEqual(resultado['estado_portada'], 'login')
        self.assertEqual(resultado['url_login'], f'http://127.0.0.1:{PUERTO}/login')
        self.assertEqual(resultado['url'], f'http://127.0.0.1:{PUERTO}/login')
        self.assertEqual(resultado['accion'], 'arrancado')
        self.assertEqual(self.responde.call_args_list[0].args, (f'http://127.0.0.1:{PUERTO}/',))
        self.assertEqual(self.responde.call_args_list[1].args, (f'http://127.0.0.1:{PUERTO}/login',))
        self.registrar.assert_called_once_with(str(self.root), 'REQ', 1, PID, PUERTO, str(self.wt), SHA)

    def test_login_relativo_tambien_se_resuelve(self):
        self._armar([(302, 'sign-in'), (200, '')])
        resultado = dw_preview.preview(str(self.root), 'REQ', 1)
        self.assertEqual(resultado['estado_portada'], 'login')
        self.assertEqual(resultado['url_login'], f'http://127.0.0.1:{PUERTO}/sign-in')

    def test_login_500_sigue_fallando_y_baja_lo_que_arranco(self):
        self._armar([(307, '/login'), (500, '')])
        with self.assertRaisesRegex(ValueError, 'la ruta de login respondió 500') as ctx:
            dw_preview.preview(str(self.root), 'REQ', 1)
        self.assertIn('proceso bajado', str(ctx.exception))
        self.killpg.assert_called_once_with(PID, signal.SIGTERM)
        self.registrar.assert_not_called()

    def test_portada_500_sigue_fallando(self):
        self._armar([(500, '')])
        with self.assertRaisesRegex(ValueError, 'la portada respondió 500'):
            dw_preview.preview(str(self.root), 'REQ', 1)
        self.registrar.assert_not_called()


class WorktreeDePreviewTest(_Temporal):
    """Candado 2: el worktree que dejó `preview` se acepta; otro repo/SHA no."""

    def setUp(self):
        super().setUp()
        self.proyecto = (self.tmp / 'app').resolve()
        self.wt = (self.tmp / 'wt').resolve()
        self.preview_dir = (self.tmp / 'wt--preview').resolve()
        for ruta in (self.proyecto, self.wt, self.preview_dir):
            ruta.mkdir()
        self.otro = (self.tmp / 'otro').resolve()
        self.otro.mkdir()
        self.entry = {'project': str(self.proyecto), 'directory': str(self.wt)}
        self.head = {str(self.proyecto): SHA, str(self.wt): SHA, str(self.preview_dir): SHA,
                     str(self.otro): SHA}
        self.comun = {str(self.proyecto): str(self.tmp / '.git'),
                      str(self.wt): str(self.tmp / '.git'),
                      str(self.preview_dir): str(self.tmp / '.git'),
                      str(self.otro): str(self.tmp / 'otro.git')}
        self.meta = {}

        def git_doble(repo, *args):
            if args == ('rev-parse', '--show-toplevel'):
                return repo
            if args == ('rev-parse', '--git-common-dir'):
                return self.comun[repo]
            if len(args) == 2 and args[0] == 'rev-parse' and args[1].endswith('^{commit}'):
                return SHA
            if args == ('rev-parse', 'HEAD'):
                return self.head[repo]
            if args == ('rev-parse', '--abbrev-ref', 'HEAD'):
                return 'HEAD'
            raise AssertionError(f'git inesperado: {repo} {args}')

        parches = [
            patch.object(dw_preview, 'git', side_effect=git_doble),
            patch.object(dw_preview, '_clean'),
            patch.object(dw_preview, '_gitdir', return_value=self.tmp / 'gitdir'),
            patch.object(dw_preview, 'metadata', side_effect=lambda ruta: self.meta.get(ruta)),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def test_acepta_el_worktree_de_preview_con_sha_abreviado(self):
        self.assertEqual(dw_preview._preview_directory(self.entry, str(self.preview_dir), SHA[:7]),
                         str(self.preview_dir))

    def test_acepta_el_mismo_worktree_con_sha_completo(self):
        self.assertEqual(dw_preview._preview_directory(self.entry, str(self.preview_dir), SHA),
                         str(self.preview_dir))

    def test_otro_sha_sigue_rechazandose_con_el_mismo_mensaje(self):
        self.head[str(self.preview_dir)] = 'b' * 40
        with self.assertRaisesRegex(ValueError, 'preview no corresponde al repositorio y SHA revisado'):
            dw_preview._preview_directory(self.entry, str(self.preview_dir), SHA)

    def test_otro_repositorio_sigue_rechazandose(self):
        self.comun[str(self.preview_dir)] = str(self.tmp / 'otro.git')
        with self.assertRaisesRegex(ValueError, 'preview no corresponde al repositorio y SHA revisado'):
            dw_preview._preview_directory(self.entry, str(self.preview_dir), SHA)

    def test_worktree_administrado_no_se_acepta_como_preview_adicional(self):
        self.meta[str(self.preview_dir)] = {'id': 'otro'}
        with self.assertRaisesRegex(ValueError, 'worktree detached dedicado'):
            dw_preview._preview_directory(self.entry, str(self.preview_dir), SHA)


class StopDelPreviewTest(unittest.TestCase):
    """Candado 3: se señala al grupo cuando el listener es un hijo del PID."""

    def setUp(self):
        self.preview = {'pid': PID, 'port': PUERTO, 'started': 'Sat Nov  7 23:42:58 2026',
                        'cwd': '/preview', 'sha': SHA}
        self.observado = {k: self.preview[k] for k in ('pid', 'started', 'cwd')}

    def test_listener_hijo_del_grupo_baja_y_no_queda_activo(self):
        kill, killpg = MagicMock(), MagicMock()
        parches = [
            patch.object(pp, 'identity', side_effect=[self.observado, None]),
            patch.object(pp, 'listeners', side_effect=[{PID + 1}, set()]),
            patch.object(pp.os, 'getpgid', side_effect=[GRUPO, GRUPO]),
            patch.object(pp.os, 'killpg', killpg),
            patch.object(pp.os, 'kill', kill),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        pp.stop(self.preview)
        killpg.assert_called_once_with(GRUPO, signal.SIGTERM)
        kill.assert_not_called()

    def test_listener_de_otro_grupo_no_recibe_senal(self):
        kill, killpg = MagicMock(), MagicMock()
        parches = [
            patch.object(pp, 'identity', return_value=self.observado),
            patch.object(pp, 'listeners', return_value={PID + 1}),
            patch.object(pp.os, 'getpgid', side_effect=[GRUPO, GRUPO + 1]),
            patch.object(pp.os, 'killpg', killpg),
            patch.object(pp.os, 'kill', kill),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        with self.assertRaisesRegex(ValueError, 'listener ajeno'):
            pp.stop(self.preview)
        killpg.assert_not_called()
        kill.assert_not_called()

    def test_tras_la_espera_sigue_vivo_y_no_escala_a_sigkill(self):
        kill, killpg, dormir = MagicMock(), MagicMock(), MagicMock()
        parches = [
            patch.object(pp, 'ESPERA_CIERRE_S', 0.2),
            patch.object(pp, 'identity', return_value=self.observado),
            patch.object(pp, 'listeners', return_value={PID + 1}),
            patch.object(pp.os, 'getpgid', return_value=GRUPO),
            patch.object(pp.os, 'killpg', killpg),
            patch.object(pp.os, 'kill', kill),
            patch.object(pp.time, 'sleep', dormir),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        with self.assertRaisesRegex(ValueError, 'preview aún activo'):
            pp.stop(self.preview)
        killpg.assert_called_once_with(GRUPO, signal.SIGTERM)
        dormir.assert_called_with(pp._INTERVALO_S)
        kill.assert_not_called()

    def test_unico_listener_sigue_recibiendo_senal_directa(self):
        kill, killpg = MagicMock(), MagicMock()
        parches = [
            patch.object(pp, 'identity', side_effect=[self.observado, None]),
            patch.object(pp, 'listeners', side_effect=[{PID}, set()]),
            patch.object(pp.os, 'getpgid', return_value=GRUPO),
            patch.object(pp.os, 'killpg', killpg),
            patch.object(pp.os, 'kill', kill),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)
        pp.stop(self.preview)
        kill.assert_called_once_with(PID, signal.SIGTERM)
        killpg.assert_not_called()


class DetenerPreviewIntegradoTest(_Temporal):
    """Candado 4: detener-preview baja el preview de una entrega integrada."""

    def setUp(self):
        super().setUp()
        self.root = self.tmp / 'inbox'
        self.root.mkdir()
        self.cwd = self.tmp / 'wt'
        self.cwd.mkdir()
        self.datos = {'id': 'REQ', 'status': 'delivered', 'project': str(self.tmp),
                      'commit': SHA, 'preview': {'pid': PID, 'port': PUERTO}}
        self.observado = {'pid': PID, 'started': 'Sat Nov  7 23:42:58 2026', 'cwd': str(self.cwd)}
        doble_run = MagicMock(side_effect=[
            SimpleNamespace(stdout='next dev --port 3199\n'),
            SimpleNamespace(stdout=f'{self.tmp}/.git/worktrees/wt\n{self.tmp}/.git\n'),
        ])
        parches = [
            patch.object(pp, 'identity', return_value=self.observado),
            patch.object(pp, 'listeners', return_value={PID}),
            patch.object(pp, 'stop'),
            patch.object(dw_preview, 'leer_recibos', return_value=[(PID, self.datos, self.root / 'r.json')]),
            patch.object(dw_preview, 'subprocess', SimpleNamespace(run=doble_run)),
        ]
        for parche in parches:
            parche.start()
            self.addCleanup(parche.stop)

    def test_entrega_integrada_en_main_se_baja(self):
        with patch.object(dw_preview, 'git', return_value=''):
            resultado = dw_preview.stop_preview(str(self.root), PID, PUERTO, 'mergeado', 'PO')
        pp.stop.assert_called_once_with(dict(self.observado, port=PUERTO))
        self.assertEqual((resultado['detenido'], resultado['puerto']), (PID, PUERTO))
        self.assertTrue((self.root / '.servidores.log').is_file())

    def test_entrega_abierta_no_integrada_sigue_negandose(self):
        with patch.object(dw_preview, 'git', side_effect=ValueError('no es ancestro')):
            with self.assertRaisesRegex(ValueError, 'se apaga con cerrar'):
                dw_preview.stop_preview(str(self.root), PID, PUERTO, 'mergeado', 'PO')
        pp.stop.assert_not_called()


if __name__ == '__main__':
    unittest.main()
