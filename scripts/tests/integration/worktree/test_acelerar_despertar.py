"""R3: candado del interbloqueo del paralelismo de `test_dev_worktree`.

El gate anidado que lanzan los tests reconstruye su entorno con `ENTORNO_SUITE`
(una whitelist: PATH, HOME, TMPDIR, ...). Un centinela en `os.environ` como
`DW_PARALELO_ACTIVO` no sobrevive: el `discover` del gate anidado vuelve a
llamar a `load_tests`, abre otro Pool de 4 desde un proceso ya forkeado y los
semáforos/pipes de multiprocessing se interbloquean (R2: 4 topes de 900 s).

Este test corre el módulo bajo `discover` en un subproceso con el entorno exacto
de un gate anidado y tope de 120 s. Espía `_SuiteParalela`: si `load_tests`
intenta abrir otro Pool, falla de inmediato (R2 rojo, R3 verde).
"""
import os
import subprocess
import sys
import unittest
from pathlib import Path

from integracion import integracion
from worktree_fixture import lento  # noqa: E402

SCRIPTS = Path(__file__).resolve().parents[3]
TOPE_S = 120


def _proceso(*args, **kwargs):
    """T1: el subproceso lo lanza el helper, no el cuerpo del test."""
    return subprocess.run(*args, **kwargs)

# Lo único que el gate pasa al hijo (dw.gate.ENTORNO_SUITE), más las marcas de
# gate anidado. PATH lleva la marca que el hijo paralelo pone en R3.
_ENTORNO_GATE = ("PATH", "HOME", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "LC_CTYPE")

_SONDA = r"""
import os, sys, unittest
sys.path.insert(0, sys.argv[2])
import test_dw_cierre as modulo
aperturas = []
class Espia(unittest.TestSuite):
    def __init__(self, casos):
        super().__init__()
        aperturas.append(len(casos))
modulo._SuiteParalela = Espia
unittest.defaultTestLoader.discover(sys.argv[2], pattern='test_dw_cierre.py')
if aperturas:
    raise SystemExit('REDESPIERTO: load_tests abrió %d pool(es) en un gate anidado' % len(aperturas))
print('SIN_REDESPERTAR')
"""


@integracion
@lento('discover anidado en subproceso Python con entorno de gate y tope de 120 s')
class DespertarParaleloTest(unittest.TestCase):
    def test_gate_anidado_no_redespierta_load_tests_bajo_discover(self):
        entorno = {clave: os.environ[clave] for clave in _ENTORNO_GATE if clave in os.environ}
        entorno['PATH'] = entorno.get('PATH', '') + os.pathsep + 'dw-paralelo-activo'
        entorno['SCRUM_SUITE_HIJA'] = '1'
        entorno['SCRUM_SUITE_SLOT'] = '0'
        try:
            resultado = _proceso(
                [sys.executable, '-c', _SONDA, str(SCRIPTS), str(SCRIPTS / 'tests')],
                env=entorno, cwd=str(SCRIPTS.parent), capture_output=True, text=True,
                timeout=TOPE_S)
        except subprocess.TimeoutExpired:
            self.fail(f'el módulo bajo discover se colgó (tope de {TOPE_S} s)')
        self.assertEqual(resultado.returncode, 0,
                         f'stdout={resultado.stdout!r} stderr={resultado.stderr!r}')
        self.assertIn('SIN_REDESPERTAR', resultado.stdout)
