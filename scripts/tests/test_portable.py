"""Primitivas portables (EJEC-P1): casos que demuestran la portabilidad.

- Ningún módulo de la línea importa `fcntl` a nivel módulo.
- Todos los módulos de la línea se importan con `fcntl` bloqueado (simula Windows).
- Candados: exclusión mutua real entre hilos + try_lock no bloqueante.
- PID vivo / terminar / puerto abierto: comportamiento observable real.
"""
import os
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
MODULOS = ["archivar", "despertar_nucleo", "focus", "inbox", "pm_sessions",
           "pr_watch", "preview_process", "stale_worktrees", "portable"]


class ImportabilidadTest(unittest.TestCase):
    def test_ningun_modulo_importa_fcntl_a_nivel_modulo(self):
        for nombre in MODULOS:
            src = (RAIZ / f"{nombre}.py").read_text(encoding="utf-8")
            # Solo cuenta el import incondicional a nivel módulo (columna 0):
            # el try/except ImportError es la rama portable misma.
            lineas = [l for l in src.splitlines()
                      if l in ("import fcntl", "from fcntl import *")]
            self.assertEqual(lineas, [], f"{nombre} importa fcntl a nivel módulo")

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
                portable.lock_shared(f2)  # no levanta: compartido admite lectores
                portable.unlock(f1)
                portable.unlock(f2)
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
