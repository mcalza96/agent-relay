"""Primitivas portables (EJEC-P1): casos que demuestran la portabilidad.

- Candado con descubrimiento: barre todos los `scripts/*.py` y
  `adapters/**/*.py` y falla ante `import fcntl`, `os.kill`/`killpg` o `lsof`
  directo fuera de `portable.py`. Los consumidores dentro del lane se migran;
  los de otro lane o un solo editor quedan en BLOQUEADOS con su dueño (STOP de
  compuerta, no se tocan acá). `lsof` como nombre de herramienta solo vale
  como argumento de `portable.run_observe` (el archivo debe importar portable).
- Todos los módulos de la línea se importan con `fcntl` bloqueado (simula Windows).
- Candados: exclusión mutua real entre hilos + try_lock no bloqueante.
- Windows: el candado bloqueante loopea LK_NBLCK (LK_LOCK se rinde a los ~10 s),
  con caso de candado retenido 10 s simulado (msvcrt y reloj falsos).
- PID vivo / terminar / puerto abierto: comportamiento observable real.
"""
import ast
import os
import re
import socket
import subprocess
import sys
import tempfile
import threading
import unittest
import unittest.mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import portable  # noqa: E402

RAIZ = Path(__file__).resolve().parents[1]
RAIZ_REPO = Path(__file__).resolve().parents[2]
MODULOS = ["archivar", "despertar_nucleo", "focus", "inbox", "pm_sessions",
           "pr_watch", "preview_process", "stale_worktrees", "portable"]

# STOP de compuerta (EJEC-P1 r2): primitivas no portables de otro lane o de un
# solo editor. No se migran en este ticket; el candado los nombra para que el
# bloqueo quede visible y se coordine con su dueño.
BLOQUEADOS = {
    "scripts/dev_worktree.py",      # PM-calidad durante D-12 (lsof, os.killpg, os.kill)
    "adapters/opencode/wake.py",    # otro lane (import fcntl a nivel módulo)
    "adapters/opencode/lanzar.py",  # otro lane (os.kill)
}

# lsof como comando directo a subprocess, fuera del chokepoint.
_PAT_LSOF_DIRECTO = re.compile(
    r"subprocess\s*\.\s*(run|Popen|call|check_output|check_call)"
    r"\s*\(\s*[\[\(]?\s*['\"]lsof['\"]")


def _archivos_descubiertos():
    vistos = {}
    for p in sorted((RAIZ_REPO / "scripts").glob("*.py")):
        vistos[p.relative_to(RAIZ_REPO).as_posix()] = p
    for p in sorted((RAIZ_REPO / "adapters").rglob("*.py")):
        vistos[p.relative_to(RAIZ_REPO).as_posix()] = p
    return vistos


def _importa_top(ruta: Path, nombre: str) -> bool:
    arbol = ast.parse(ruta.read_text(encoding="utf-8"))
    for nodo in ast.walk(arbol):
        if isinstance(nodo, ast.Import):
            if any(a.name.split(".")[0] == nombre for a in nodo.names):
                return True
        elif isinstance(nodo, ast.ImportFrom):
            if nodo.module and nodo.module.split(".")[0] == nombre:
                return True
    return False


def _lineas_codigo(ruta: Path) -> str:
    return "\n".join(
        linea for linea in ruta.read_text(encoding="utf-8").splitlines()
        if not linea.lstrip().startswith("#"))


class DescubrimientoTest(unittest.TestCase):
    def test_candado_cubre_todo_lo_descubierto(self):
        vistos = _archivos_descubiertos()
        for esperado in ("scripts/portable.py", "scripts/dev_worktree.py",
                         "adapters/opencode/wake.py", "adapters/opencode/lanzar.py",
                         "scripts/despertar_nucleo.py", "scripts/preview_process.py",
                         "scripts/stale_worktrees.py"):
            self.assertIn(esperado, vistos, f"el candado no ve {esperado}")
        self.assertGreater(len(vistos), len(MODULOS),
                           "el candado debe ver más que la lista fija r1")

    def test_sin_import_fcntl_fuera_de_portable_ni_bloqueados(self):
        mal = []
        for rel, ruta in _archivos_descubiertos().items():
            if rel in BLOQUEADOS or rel == "scripts/portable.py":
                continue
            if _importa_top(ruta, "fcntl"):
                mal.append(rel)
        self.assertEqual(mal, [], f"import fcntl fuera del chokepoint: {mal}")

    def test_sin_os_kill_fuera_de_portable_ni_bloqueados(self):
        mal = []
        for rel, ruta in _archivos_descubiertos().items():
            if rel in BLOQUEADOS or rel == "scripts/portable.py":
                continue
            arbol = ast.parse(ruta.read_text(encoding="utf-8"))
            for nodo in ast.walk(arbol):
                if (isinstance(nodo, ast.Attribute) and nodo.attr in ("kill", "killpg")
                        and isinstance(nodo.value, ast.Name) and nodo.value.id == "os"):
                    mal.append(f"{rel}:{nodo.lineno}")
                    break
                if (isinstance(nodo, ast.ImportFrom) and nodo.module == "os"
                        and any(a.name in ("kill", "killpg") for a in nodo.names)):
                    mal.append(f"{rel}:{nodo.lineno}")
                    break
        self.assertEqual(mal, [], f"os.kill/killpg fuera del chokepoint: {mal}")

    def test_lsof_solo_a_traves_de_portable(self):
        directos, sin_chokepoint = [], []
        for rel, ruta in _archivos_descubiertos().items():
            if rel in BLOQUEADOS or rel == "scripts/portable.py":
                continue
            codigo = _lineas_codigo(ruta)
            if "lsof" not in codigo:
                continue
            if _PAT_LSOF_DIRECTO.search(codigo):
                directos.append(rel)
            if not _importa_top(ruta, "portable"):
                sin_chokepoint.append(rel)
        self.assertEqual(directos, [], f"lsof directo a subprocess: {directos}")
        self.assertEqual(sin_chokepoint, [],
                         f"lsof sin pasar por portable: {sin_chokepoint}")

    def test_portable_solo_importa_stdlib(self):
        arbol = ast.parse((RAIZ / "portable.py").read_text(encoding="utf-8"))
        for nodo in ast.walk(arbol):
            if isinstance(nodo, ast.Import):
                modulos = [a.name.split(".")[0] for a in nodo.names]
            elif isinstance(nodo, ast.ImportFrom):
                modulos = [nodo.module.split(".")[0]] if nodo.module else []
            else:
                continue
            for mod in modulos:
                self.assertIn(mod, sys.stdlib_module_names,
                              f"portable importa {mod}, fuera de stdlib")


class ImportabilidadTest(unittest.TestCase):
    def test_todo_se_importa_sin_fcntl(self):
        codigo = ("import sys; sys.path.insert(0, %r); "
                  "sys.modules['fcntl'] = None; "  # bloquear fcntl simula Windows
                  "import %s; print('OK ' + %r)")
        for nombre in MODULOS:
            with self.subTest(modulo=nombre):
                r = subprocess.run([sys.executable, "-c", codigo % (str(RAIZ), nombre, nombre)],
                                   capture_output=True, text=True, timeout=60)
                self.assertEqual(r.returncode, 0, r.stderr[-2000:])
                self.assertIn("OK " + nombre, r.stdout)


class CandadosTest(unittest.TestCase):
    def test_exclusion_mutua_y_relevo(self):
        with tempfile.NamedTemporaryFile("w+", delete=False) as tmp:
            ruta = tmp.name
        try:
            with open(ruta, "w+") as f1, open(ruta, "w+") as f2:
                portable.lock_exclusive(f1)
                self.assertFalse(portable.try_lock_exclusive(f2))
                portable.unlock(f1)
                self.assertTrue(portable.try_lock_exclusive(f2))
                portable.unlock(f2)
        finally:
            os.unlink(ruta)

    def test_otro_hilo_espera_el_candado(self):
        with tempfile.NamedTemporaryFile("w+", delete=False) as tmp:
            ruta = tmp.name
        tomado = threading.Event()
        suelta = threading.Event()
        try:
            def keeping():
                with open(ruta, "w+") as f:
                    portable.lock_exclusive(f)
                    tomado.set()
                    self.assertTrue(suelta.wait(10))
            t = threading.Thread(target=keeping)
            t.start()
            self.assertTrue(tomado.wait(10))
            with open(ruta, "w+") as f:
                self.assertFalse(portable.try_lock_exclusive(f))
            suelta.set()
            t.join(10)
            self.assertFalse(t.is_alive())
            with open(ruta, "w+") as f:
                self.assertTrue(portable.try_lock_exclusive(f))
                portable.unlock(f)
        finally:
            os.unlink(ruta)

    def test_compartido_admite_lectores(self):
        with tempfile.NamedTemporaryFile("w+", delete=False) as tmp:
            ruta = tmp.name
        try:
            with open(ruta, "r+") as f1, open(ruta, "r") as f2:
                portable.lock_shared(f1)
                portable.lock_shared(f2)  # no levanta: compartido admite lectores (POSIX)
                portable.unlock(f1)
                portable.unlock(f2)
        finally:
            os.unlink(ruta)


class BloqueoWindowsTest(unittest.TestCase):
    """El candado bloqueante no se rinde a los ~10 s como LK_LOCK (bug r1).

    Simula Windows (sin fcntl, con msvcrt falso) y un candado retenido 10 s
    (reloj falso): lock_exclusive debe esperar y tomarlo, try_lock debe
    volver al tiro con False. lock_shared usa el mismo loop.
    """

    def _falso(self, retenido_seg):
        reloj = [0.0]
        llamadas = [0]

        class MsvcrtFalso:
            LK_NBLCK = 0x40
            LK_UNLCK = 0x80

            def locking(self, fd, modo, nbytes):
                llamadas[0] += 1
                if modo == self.LK_UNLCK:
                    return 0
                if reloj[0] < retenido_seg:  # otro proceso lo retiene
                    raise OSError(13, "Permission denied")
                return 0

        def dormir(s):
            reloj[0] += s

        return MsvcrtFalso(), dormir, reloj, llamadas

    def test_bloqueo_espera_retenido_mas_de_10s_simulado(self):
        falso, dormir, reloj, llamadas = self._falso(10.0)
        with tempfile.NamedTemporaryFile("w+", delete=False) as tmp:
            ruta = tmp.name
        try:
            with unittest.mock.patch.object(portable, "fcntl", None), \
                 unittest.mock.patch.object(portable, "msvcrt", falso), \
                 unittest.mock.patch.object(portable.time, "sleep", dormir):
                with open(ruta, "w+") as f:
                    portable.lock_exclusive(f)  # no levanta: esperó el candado
                self.assertGreaterEqual(reloj[0], 10.0)
                self.assertGreater(llamadas[0], 100)  # loop, no intento único
        finally:
            os.unlink(ruta)

    def test_try_lock_windows_no_espera(self):
        falso, dormir, reloj, llamadas = self._falso(3600.0)
        with tempfile.NamedTemporaryFile("w+", delete=False) as tmp:
            ruta = tmp.name
        try:
            with unittest.mock.patch.object(portable, "fcntl", None), \
                 unittest.mock.patch.object(portable, "msvcrt", falso), \
                 unittest.mock.patch.object(portable.time, "sleep", dormir):
                with open(ruta, "w+") as f:
                    self.assertFalse(portable.try_lock_exclusive(f))
                self.assertEqual(reloj[0], 0.0)
                self.assertEqual(llamadas[0], 1)  # un intento, sin loop
        finally:
            os.unlink(ruta)


class ProcesosPuertosTest(unittest.TestCase):
    def test_pid_propio_vivo_e_invalido_no(self):
        self.assertTrue(portable.pid_alive(os.getpid()))
        self.assertFalse(portable.pid_alive(1 << 30))
        self.assertFalse(portable.pid_alive(0))
        self.assertFalse(portable.pid_alive(-3))

    def test_terminate_baja_un_proceso_real(self):
        p = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
        try:
            self.assertTrue(portable.pid_alive(p.pid))
            portable.terminate(p.pid)
            p.wait(timeout=10)
            self.assertIsNotNone(p.returncode)
        finally:
            if p.poll() is None:
                p.kill()
                p.wait()

    def test_puerto_abierto_y_cerrado(self):
        s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        s.bind(("127.0.0.1", 0))
        s.listen(1)
        puerto = s.getsockname()[1]
        try:
            self.assertTrue(portable.port_open(puerto))
        finally:
            s.close()
        for _ in range(50):  # reintento corto por TIME_WAIT del SO
            if not portable.port_open(puerto):
                break
        self.assertFalse(portable.port_open(puerto))

    def test_run_observe_convierte_herramienta_ausente_en_valueerror(self):
        with unittest.mock.patch.object(portable.subprocess, "run",
                                        side_effect=FileNotFoundError("lsof")):
            with self.assertRaisesRegex(ValueError, "ausente"):
                portable.run_observe("lsof", "-v")


if __name__ == "__main__":
    unittest.main()
