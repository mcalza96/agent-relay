"""PID-ZOMBIE · un zombie no retiene cupos ni candados (M-2949).

Tres candados: un zombie real cuenta como muerto, el semáforo recupera un
`cupo-*` huérfano y ningún .py de producción vuelve a usar `os.kill(x, 0)`.
"""
import json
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


def _reap(pid: int) -> None:
    try:
        os.waitpid(pid, 0)
    except ChildProcessError:
        pass


def _rango_funcion(texto: str, nombre: str) -> tuple[int, int] | None:
    """(inicio, fin) 1-based e inclusivo de `function nombre(...) {...}`."""
    lineas = texto.splitlines()
    for i, linea in enumerate(lineas):
        if re.search(rf"\bfunction\s+{re.escape(nombre)}\s*\(", linea):
            profundidad = 0
            for j in range(i, len(lineas)):
                profundidad += lineas[j].count("{") - lineas[j].count("}")
                if j > i and profundidad == 0:
                    return i + 1, j + 1
    return None


def _texto_funcion(texto: str, nombre: str) -> str:
    """Fuente literal de la función, para correrla con node sin copiar su lógica."""
    rango = _rango_funcion(texto, nombre)
    if rango is None:
        raise AssertionError(f"no existe function {nombre} en el adapter JS")
    return "\n".join(texto.splitlines()[rango[0] - 1:rango[1]]).replace(
        "export function", "function", 1)


@integracion
class PidZombieTest(unittest.TestCase):
    def zombie(self) -> int:
        pid = _zombie()
        self.addCleanup(_reap, pid)
        return pid

    @staticmethod
    def reap(pid: int) -> None:
        _reap(pid)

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


@integracion
class PidVivoJsTest(unittest.TestCase):
    def test_zombie_real_da_muerto_en_la_funcion_js(self):
        # Candado M-3112: el mismo zombie del candado 1, ahora en el adapter JS.
        pid = _zombie()
        self.addCleanup(_reap, pid)
        ruta = Path(HERE).resolve().parents[1] / "adapters/opencode/inbox.js"
        fuente = _texto_funcion(ruta.read_text(), "pidVivo")
        codigo = ('import { execFileSync } from "node:child_process";\n'
                  + fuente + "\n"
                  + "console.log(JSON.stringify(["
                  + "pidVivo(Number(process.argv[2])), pidVivo(process.pid), pidVivo(99999999)]));\n")
        with tempfile.TemporaryDirectory() as directorio:
            modulo = Path(directorio, "pid_vivo_prueba.mjs")
            modulo.write_text(codigo)
            salida = subprocess.run(["node", str(modulo), str(pid)],
                                    capture_output=True, text=True, timeout=30)
        self.assertEqual(salida.returncode, 0, salida.stderr)
        # zombie → muerto; este proceso → vivo; PID inexistente → muerto
        self.assertEqual(json.loads(salida.stdout), [False, True, False])


class SinKill0Test(unittest.TestCase):
    def test_ningun_py_de_produccion_prueba_vida_con_kill_0(self):
        # Candado 3: una sola función, un solo punto de edición.
        raiz = Path(HERE).resolve().parents[1]
        patron = re.compile(r"os\.kill\(\s*[^,()]+,\s*0\s*\)")
        hallados = []
        revisados = 0
        for base in ("scripts", "adapters"):
            for path in (raiz / base).rglob("*.py"):
                if "tests" in path.parts or path.name == "pid_vivo.py":
                    continue
                revisados += 1
                for numero, linea in enumerate(path.read_text().splitlines(), 1):
                    if patron.search(linea):
                        hallados.append(f"{path.relative_to(raiz)}:{numero}: {linea.strip()}")
        self.assertGreater(revisados, 0, "el candado revisó 0 .py: raiz mal resuelta")
        self.assertEqual(hallados, [])

    def test_ningun_js_de_produccion_prueba_vida_con_kill_0_fuera_de_pidVivo(self):
        # Candado M-3112: process.kill(x, 0) solo dentro de la única función pidVivo.
        raiz = Path(HERE).resolve().parents[1]
        patron = re.compile(r"process\.kill\(\s*[^,()]+,\s*0\s*\)")
        hallados = []
        revisados = 0
        for path in (raiz / "adapters").rglob("*.js"):
            revisados += 1
            texto = path.read_text()
            rango = _rango_funcion(texto, "pidVivo")
            permitidas = range(rango[0], rango[1] + 1) if rango else range(0)
            for numero, linea in enumerate(texto.splitlines(), 1):
                if patron.search(linea) and numero not in permitidas:
                    hallados.append(f"{path.relative_to(raiz)}:{numero}: {linea.strip()}")
        self.assertGreater(revisados, 0, "el candado revisó 0 .js: raiz mal resuelta")
        self.assertEqual(hallados, [])


if __name__ == "__main__":
    unittest.main()
