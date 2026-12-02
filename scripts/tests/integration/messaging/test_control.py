import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from worktree_fixture import lento  # noqa: E402

import messaging.mailbox as inbox
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

CONTROL_SH = Path(__file__).resolve().parents[4] / 'adapters/opencode/control.sh'


@salta_en_rapido
@lento('shell real: control.sh resuelve la gestión absoluta y lee el buzón del fixture')
class ControlTest(unittest.TestCase):
    def _invocar(self, invocation, project, env):
        """control.sh en proceso hijo (proceso del helper, no del test: regla T1)."""
        return subprocess.run(['bash', invocation, str(project)],
                              cwd=CONTROL_SH.parents[2], env=env,
                              capture_output=True, text=True)

    def test_control_resuelve_gestion_absoluta_y_muestra_pendientes(self):
        with tempfile.TemporaryDirectory() as temp:
            base=Path(temp)
            project=base/'app'; project.mkdir()
            root=base/'hermano/inbox'
            root.mkdir(parents=True)
            config_local(project).write_text(f'gestion = "{root.parent}"\n')
            inbox.send(str(root),'PO','PM-test','[encargo] MENSAJE_FIXTURE')
            # El fixture no consulta la DB operativa ni depende de sqlite3 instalado.
            fakebin=base/'bin'; fakebin.mkdir()
            sqlite=fakebin/'sqlite3'; sqlite.write_text('#!/bin/sh\nexit 0\n'); sqlite.chmod(0o755)
            env={k:v for k,v in os.environ.items() if k not in ('SCRUM_GESTION','GESTION')}
            env['PATH']=str(fakebin)+os.pathsep+env['PATH']
            for invocation in [str(CONTROL_SH), str(CONTROL_SH.relative_to(CONTROL_SH.parents[2]))]:
                result=self._invocar(invocation, project, env)
                self.assertEqual(result.returncode,0,result.stderr)
                self.assertIn(f'pedidos en {root}/.lanzar', result.stdout)
                self.assertIn('MENSAJE_FIXTURE', result.stdout)


class DeudaTMailboxTest(unittest.TestCase):
    """Candado 1 del ticket: la deuda T de mailbox/ está saldada en los 2 archivos."""

    def test_frontera_sin_deuda_ni_violaciones_t_en_mailbox(self):
        # Higiene del repo, no comportamiento (familia de los meta-tests -T).
        # Sin sys.path/sys.modules en la cabecera: stdlib y rutas resueltas aquí.
        import importlib.util
        from pathlib import Path

        raiz = Path(__file__).resolve().parents[4]
        tabla = raiz / 'scripts' / 'frontera.txt'
        nombres = ('test_control.py', 'test_zombis_pty.py')
        lineas_t = [linea for linea in tabla.read_text(encoding='utf-8').splitlines()
                    if linea.startswith('T') and any(n in linea for n in nombres)]
        espec = importlib.util.spec_from_file_location(
            '_frontera_mailbox', str(raiz / 'scripts/gate/boundary.py'))
        frontera = importlib.util.module_from_spec(espec)
        espec.loader.exec_module(frontera)
        violaciones = set()
        for nombre in nombres:
            ruta = (raiz / 'scripts/tests/integration/messaging' / nombre).resolve()
            rel = ruta.relative_to(raiz).as_posix()
            violaciones.update(v for v in frontera._violaciones_test(rel, ruta)
                               if v[0] in ('T1', 'T2', 'T3'))
        self.assertEqual(
            (len(lineas_t), len(violaciones)), (0, 0),
            'candado 1: %d líneas T en frontera.txt y %d violaciones T1/T2/T3 en mailbox/'
            % (len(lineas_t), len(violaciones)))
