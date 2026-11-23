"""PID-ZOMBIE · un zombie no retiene cupos ni candados (M-2949).

Tres candados: un zombie real cuenta como muerto, el semáforo recupera un
`cupo-*` huérfano y ningún .py de producción vuelve a usar `os.kill(x, 0)`.
"""
import os
import re
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, ".."))

from integracion import integracion  # noqa: E402

# Sobre main (sin el módulo nuevo) cae a la copia vieja: el rojo es por el
# zombie, no por un ImportError del módulo que agrega este ticket.
try:
    from pid_vivo import pid_vivo
except ImportError:  # pragma: no cover - solo main, sin el fix
    from suite_semaforo import _vivo as pid_vivo
import suite_semaforo  # noqa: E402


def _kill0(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


def _zombie() -> int:
    """Hijo que ya salió sin recoger: su PID queda en estado Z hasta el wait."""
    pid = os.fork()
    if pid == 0:
        os._exit(0)
    for _ in range(500):
        estado = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)],
                                capture_output=True, text=True).stdout.strip()
        if estado.startswith("Z"):
            return pid
        time.sleep(0.01)
    raise AssertionError(f"el hijo {pid} no quedó zombie")


@integracion
class PidZombieTest(unittest.TestCase):
    def zombie(self) -> int:
        pid = _zombie()
        self.addCleanup(self.reap, pid)
        return pid

    @staticmethod
    def reap(pid: int) -> None:
        try:
            os.waitpid(pid, 0)
        except ChildProcessError:
            pass

    def test_zombie_real_cuenta_como_muerto(self):
        # Candado 1: kill 0 dice vivo, ps dice Z; pid_vivo debe decir muerto.
        pid = self.zombie()
        self.assertTrue(_kill0(pid))
        self.assertFalse(pid_vivo(pid))

    def test_inexistente_y_permiso_denegado(self):
        self.assertTrue(pid_vivo(os.getpid()))
        self.assertFalse(pid_vivo(99999999))
        falso = mock.Mock()
        falso.kill.side_effect = PermissionError
        falso.getpid.return_value = os.getpid()
        with mock.patch.object(sys.modules[pid_vivo.__module__], "os", falso):
            self.assertTrue(pid_vivo(4242))  # EPERM sigue contando como vivo

    def test_semaforo_recupera_cupo_de_dueno_zombie(self):
        # Candado 2: el cupo del zombie se libera y lo toma este proceso.
        pid = self.zombie()
        with tempfile.TemporaryDirectory() as directorio:
            cupo = Path(directorio, "cupo-0")
            cupo.mkdir()
            (cupo / "pid").write_text(str(pid))
            self.assertTrue((cupo / "pid").exists())
            with mock.patch.dict(os.environ, {suite_semaforo.DIR_ENV: directorio}), \
                 mock.patch.object(suite_semaforo, "TOPE_SUITES", 1):
                self.assertEqual(suite_semaforo.intentar(), 0)
                self.assertEqual(suite_semaforo._dueno_de(0, directorio), os.getpid())
                suite_semaforo.liberar(0, directorio)


class SinKill0Test(unittest.TestCase):
    def test_ningun_py_de_produccion_prueba_vida_con_kill_0(self):
        # Candado 3: una sola función, un solo punto de edición.
        raiz = Path(HERE, "../..")
        patron = re.compile(r"os\.kill\(\s*[^,()]+,\s*0\s*\)")
        hallados = []
        for base in ("scripts", "adapters"):
            for path in (raiz / base).rglob("*.py"):
                if "tests" in path.parts or path.name == "pid_vivo.py":
                    continue
                for numero, linea in enumerate(path.read_text().splitlines(), 1):
                    if patron.search(linea):
                        hallados.append(f"{path.relative_to(raiz)}:{numero}: {linea.strip()}")
        self.assertEqual(hallados, [])


if __name__ == "__main__":
    unittest.main()
