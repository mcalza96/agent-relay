"""LANZAR-SESION: el CLI del dev nace en su propia sesión y grupo de procesos.

Sin esto el harness del lanzador (p. ej. un PM codex) mata el grupo al cerrar
su llamada de herramienta y se lleva al dev: murió ~1 s tras recibir el prompt.
"""
import os
import signal
import sys
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from integracion import integracion  # noqa: E402
import launcher.launch as lanzar  # noqa: E402
from worktree_fixture import lento  # noqa: E402

FALSO = "import time; print('SID-1', flush=True); time.sleep(60)"


@integracion
@lento('lanza un CLI real con su propia sesión y grupo de procesos')
class LanzarSesionTest(unittest.TestCase):
    def test_el_cli_nace_en_su_propia_sesion_y_grupo(self):
        vistos = []
        parse = lambda line: line.strip() or None
        with mock.patch.object(lanzar, "_detach_reap", lambda proc, *a: vistos.append(proc)):
            lanzar._stream_run([sys.executable, "-c", FALSO], "x", os.getcwd(), lambda sid: None, parse)
        proc, = vistos
        try:
            self.assertNotEqual(os.getpgid(proc.pid), os.getpgid(0))
            self.assertNotEqual(os.getsid(proc.pid), os.getsid(0))
        finally:
            os.kill(proc.pid, signal.SIGKILL)
            proc.wait()


if __name__ == "__main__":
    unittest.main()
