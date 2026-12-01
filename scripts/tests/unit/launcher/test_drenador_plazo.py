"""DRENADOR-PLAZO: el drenador del stream no pone plazo al dev.

El timer que se armaba en el nieto llamaba a ``proc.kill`` sobre un Popen
que es hijo del padre, no del nieto: ``poll()`` confunde el ECHILD con
"ya terminó", fija returncode = 0 y el kill nunca se envía. Si funcionara,
mataría devs sanos de 10-60 min. El plazo de 300 s sigue vivo solo en el
arranque (``_stream_run``), donde sí corta un CLI que no anuncia sesión.
"""
import inspect
import os
import sys
import types
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import launcher.launch as lanzar  # noqa: E402


class _SalidaNieto(Exception):
    """Corta la ejecución simulada del nieto en lugar de un os._exit real."""


class DrenadorPlazoTest(unittest.TestCase):
    def _drenar(self, started):
        """Cuerpo del nieto con dobles y reloj inyectado: sin fork real."""
        reloj = [900.0]  # 15 min: dev sano, muy por encima de los 300 s
        trozos = []
        timers = []

        def leer(fd, n):
            reloj[0] += 200.0
            if len(trozos) < 4:  # sigue produciendo salida tras el vencimiento
                trozos.append(b"salida\n")
                return b"salida\n"
            return b""

        def timer_falso(segundos, accion):
            t = mock.Mock()

            def arrancar():
                timers.append(segundos)
                accion()  # simula el vencimiento sin dormir
            t.start.side_effect = arrancar
            return t

        proc = mock.Mock()
        proc.stdout.fileno.return_value = 5
        errores = mock.Mock()
        errores.fileno.return_value = 6

        so = types.SimpleNamespace(
            fork=mock.Mock(side_effect=[0, 0]),  # entra al try y sigue como nieto
            waitpid=mock.Mock(),
            _exit=mock.Mock(side_effect=_SalidaNieto),
            setsid=mock.Mock(), chdir=mock.Mock(), close=mock.Mock(),
            sysconf=mock.Mock(return_value=8), read=mock.Mock(side_effect=leer),
        )
        reloj_mod = types.SimpleNamespace(monotonic=lambda: reloj[0])
        hilos = types.SimpleNamespace(Timer=timer_falso)

        # El parámetro `started` solo servía al timer borrado: el candado
        # corre tanto sobre el código viejo como sobre el nuevo.
        parametros = inspect.signature(lanzar._detach_reap).parameters
        args = (proc, errores, started) if "started" in parametros else (proc, errores)
        with mock.patch.object(lanzar, "os", so), \
             mock.patch.object(lanzar, "time", reloj_mod), \
             mock.patch.object(lanzar, "threading", hilos):
            with self.assertRaises(_SalidaNieto):
                lanzar._detach_reap(*args)
        return proc, trozos, timers

    def test_drenador_no_mata_dev_que_sigue_produciendo_salida(self):
        # Con reloj en 900 s y started=0.0, el timer viejo calcula
        # restante = max(1, 300 - 900) = 1 y dispara proc.kill al arrancar.
        proc, trozos, timers = self._drenar(0.0)
        self.assertEqual(timers, [])
        proc.kill.assert_not_called()
        self.assertEqual(trozos, [b"salida\n"] * 4)  # drenó hasta EOF
        proc.wait.assert_called_once_with()

    def test_estatico_plazo_sigue_en_arranque_y_no_en_drenador(self):
        arranque = inspect.getsource(lanzar._stream_run)
        drenador = inspect.getsource(lanzar._detach_reap)
        self.assertIn("threading.Timer(_LIMITE_CLI_S, proc.kill)", arranque)
        self.assertEqual(lanzar._LIMITE_CLI_S, 300)  # no se cambia el valor
        self.assertNotIn("Timer", drenador)
        self.assertNotIn("kill", drenador)


if __name__ == "__main__":
    unittest.main()
