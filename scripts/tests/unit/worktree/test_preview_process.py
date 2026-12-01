import sys
from pathlib import Path
import unittest
from unittest.mock import patch
import worktree.preview_process as pp

class PreviewProcessTest(unittest.TestCase):
    def setUp(self):
        self.preview={'pid':1234,'started':'sáb.  7 nov 23:42:58 2026','cwd':'/preview','port':3106,'sha':'a'*40}
        self.expected={k:self.preview[k] for k in ('pid','started','cwd')}

    def test_pid_reutilizado_no_recibe_senal(self):
        with patch.object(pp,'identity',return_value=dict(self.expected,started='nuevo')), patch.object(pp.os,'kill') as kill:
            with self.assertRaisesRegex(ValueError,'reutilizado'):pp.stop(self.preview)
            kill.assert_not_called()

    def test_listener_ajeno_no_recibe_senal(self):
        with patch.object(pp,'identity',return_value=self.expected), patch.object(pp,'listeners',return_value={1234,999}), patch.object(pp.os,'kill') as kill:
            with self.assertRaisesRegex(ValueError,'ajeno'):pp.stop(self.preview)
            kill.assert_not_called()

    def test_terminando_no_autoriza_cierre_y_no_escala(self):
        with patch.object(pp,'identity',return_value=self.expected), patch.object(pp,'listeners',return_value={1234}), patch.object(pp.os,'kill') as kill:
            with self.assertRaisesRegex(ValueError,'aún activo'):pp.stop(self.preview)
            kill.assert_called_once_with(1234,pp.signal.SIGTERM)

    def test_terminado_y_puerto_libre_es_idempotente(self):
        with patch.object(pp,'identity',return_value=None), patch.object(pp,'listeners',return_value=set()), patch.object(pp.os,'kill') as kill:
            pp.stop(self.preview)
            kill.assert_not_called()

    def test_pid_muerto_con_listener_ajeno_no_envia_senal(self):
        with patch.object(pp,'identity',return_value=None), patch.object(pp,'listeners',return_value={999}) as listeners, patch.object(pp.os,'kill') as kill, patch.object(pp.os,'killpg') as killpg:
            try:
                pp.stop(self.preview)
            except ValueError as exc:
                self.fail(f'pid muerto lanzó error: {exc}')
            listeners.assert_not_called()
            kill.assert_not_called()
            killpg.assert_not_called()

    def test_lstart_se_observa_en_locale_c_sin_mutar_entorno(self):
        import os
        from types import SimpleNamespace
        with patch.dict(os.environ, {'LC_ALL': 'es_CL.UTF-8'}), patch.object(pp.subprocess, 'run', side_effect=[
                SimpleNamespace(returncode=0, stdout='Sat Nov  7 23:42:58 2026\n'),
                SimpleNamespace(returncode=0, stdout='p1234\nn/preview\n')]) as run:
            observed = pp.identity(1234)
            self.assertEqual(observed, dict(self.expected, started='Sat Nov  7 23:42:58 2026', cwd=str(Path('/preview').resolve())))
            self.assertTrue(all(call.kwargs['env']['LC_ALL'] == 'C' for call in run.call_args_list))
            self.assertEqual(os.environ['LC_ALL'], 'es_CL.UTF-8')

    def test_alive_acepta_mismo_inicio_ingles_espanol_en_ambas_direcciones(self):
        english = dict(self.expected, started='Sat Nov  7 23:42:58 2026')
        dotted = dict(self.expected, started='sáb.  7 nov. 23:42:58 2026')
        for observed, expected in [(english, self.preview), (self.expected, english), (english, dotted), (dotted, english)]:
            with self.subTest(observed=observed), patch.object(pp, 'identity', return_value=observed):
                self.assertTrue(pp.alive(expected))

    def test_fecha_distinta_y_cwd_distinto_rechazan_identidad(self):
        for started in ['Sat Nov  7 23:42:59 2026', 'Sat Nov  7 23:43:58 2026',
                        'Sat Nov  7 22:42:58 2026', 'Sun Nov  8 23:42:58 2026',
                        'Wed Oct  7 23:42:58 2026', 'Fri Nov  7 23:42:58 2025']:
            with self.subTest(started=started):
                self.assertFalse(pp.same_identity(dict(self.expected, started=started), self.preview))
        self.assertFalse(pp.same_identity(dict(self.expected, cwd='/otro'), self.preview))
        self.assertFalse(pp.same_identity(dict(self.expected, pid=999), self.preview))

    def test_fechas_desconocidas_ambiguas_o_invalidas_fallan_cerrado(self):
        for started in ['original', '07/11/2026 23:42:58', 'Sat 11 7 23:42:58 2026',
                        'Sat Nov 31 23:42:58 2026', 'Sun Nov 7 23:42:58 2026',
                        'Sat Nov 7 24:42:58 2026', 'Sat Nov 7 23:60:58 2026', '', None]:
            unknown = dict(self.expected, started=started)
            with self.subTest(started=started), patch.object(pp, 'identity', return_value=unknown), patch.object(pp.os, 'kill') as kill:
                self.assertFalse(pp.alive(unknown))
                with self.assertRaisesRegex(ValueError, 'reutilizado'):
                    pp.stop(dict(unknown, port=3106))
                kill.assert_not_called()
        self.assertFalse(pp.same_identity({'started': self.preview['started']}, {'started': self.preview['started']}))

    def test_stop_acepta_legacy_y_sigue_exigiendo_puerto_libre(self):
        english = dict(self.expected, started='Sat Nov  7 23:42:58 2026')
        with patch.object(pp, 'identity', side_effect=[english, None]), patch.object(pp, 'listeners', side_effect=[{1234}, set()]), patch.object(pp.os, 'kill') as kill:
            pp.stop(self.preview)
            kill.assert_called_once_with(1234, pp.signal.SIGTERM)
        with patch.object(pp, 'identity', return_value=english), patch.object(pp, 'listeners', return_value={999}), patch.object(pp.os, 'kill') as kill:
            with self.assertRaisesRegex(ValueError, 'ajeno'):
                pp.stop(self.preview)
            kill.assert_not_called()
        with patch.object(pp, 'identity', return_value=english), patch.object(pp, 'listeners', side_effect=[{1234}, set()]), patch.object(pp.os, 'kill') as kill:
            with self.assertRaisesRegex(ValueError, 'aún activo'):
                pp.stop(self.preview)
            kill.assert_called_once_with(1234, pp.signal.SIGTERM)
