"""PID-ZOMBIE · un zombie no retiene candados (M-2949).

Dos candados: un zombie real cuenta como muerto y ningún .py de producción
vuelve a usar `os.kill(x, 0)` directo (solo `pid_vivo` lo envuelve).
"""
import os
import re
import subprocess
import sys
import time
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))

# r3: el descubrimiento por ruta mete `scripts/tests/integration/core` en
# sys.path y deja los paquetes de tests `core`/`dist` en sys.modules, tapando
# los de produccion que `install` reexporta; ademas `scripts/tests` no esta en
# el path. La cabecera ya no toca sys.path ni sys.modules a nivel de modulo:
# un helper quita SOLO las entradas de paquetes de tests y carga
# `worktree_fixture` por ruta (su cabecera pone `scripts/tests` y `scripts`
# en el path, igual que bajo `discover -s scripts/tests`).
import importlib.util


def _preparar_imports():
    for _nombre in ("core", "dist"):
        _mod = sys.modules.get(_nombre)
        _archivo = getattr(_mod, "__file__", "") or ""
        if "/tests/integration/" in _archivo.replace(os.sep, "/"):
            sys.modules.pop(_nombre, None)
    for _ruta in list(sys.path):
        _norm = _ruta.replace(os.sep, "/")
        if "/tests/integration" in _norm or "/tests/unit" in _norm:
            sys.path.remove(_ruta)
    if "worktree_fixture" in sys.modules:
        return
    _raiz = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    _spec = importlib.util.spec_from_file_location(
        "worktree_fixture", os.path.join(_raiz, "worktree_fixture.py"))
    _modulo = importlib.util.module_from_spec(_spec)
    sys.modules["worktree_fixture"] = _modulo
    _spec.loader.exec_module(_modulo)


_preparar_imports()

from integracion import integracion
from worktree_fixture import lento
from core.paths import script  # fuente real del módulo movido

# Sobre main (sin el módulo nuevo) cae a la copia vieja: el rojo es por el
# zombie, no por un ImportError del módulo que agrega este ticket.
from pid_vivo import pid_vivo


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


@integracion
@lento('fork/ps reales: zombie verdadero, kill 0 y waitpid en el fixture')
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


class SinKill0Test(unittest.TestCase):
    def test_ningun_py_de_produccion_prueba_vida_con_kill_0(self):
        # Candado 3: una sola función, un solo punto de edición.
        raiz = Path(HERE).resolve().parents[3]
        patron = re.compile(r"os\.kill\(\s*[^,()]+,\s*0\s*\)")
        hallados = []
        revisados = 0
        for base in ("scripts", "adapters"):
            for path in (raiz / base).rglob("*.py"):
                if "tests" in path.parts or path == script("pid_vivo"):
                    continue
                revisados += 1
                for numero, linea in enumerate(path.read_text().splitlines(), 1):
                    if patron.search(linea):
                        hallados.append(f"{path.relative_to(raiz)}:{numero}: {linea.strip()}")
        self.assertGreater(revisados, 0, "el candado revisó 0 .py: raiz mal resuelta")
        self.assertEqual(hallados, [])

    def test_ningun_js_de_produccion_prueba_vida_con_kill_0_fuera_de_pidVivo(self):
        # Candado M-3112: process.kill(x, 0) solo dentro de la única función pidVivo.
        raiz = Path(HERE).resolve().parents[3]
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


class DeudaTRepetidaTest(unittest.TestCase):
    """r2: sobre la base el rojo debe fallar con mensaje claro, no con un error de import."""

    def test_entradas_t_borradas(self):
        nombre = Path(__file__).name
        frontera = Path(__file__).resolve().parents[3] / "frontera.txt"
        propias = [linea for linea in frontera.read_text(encoding="utf-8").splitlines()
                   if linea.startswith("T") and nombre in linea]
        self.assertFalse(
            propias,
            "sin el fix no existe 'integracion' en esta ruta: "
            f"la base aún tiene {len(propias)} entradas T de {nombre} en 'frontera.txt'",
        )


if __name__ == "__main__":
    unittest.main()
