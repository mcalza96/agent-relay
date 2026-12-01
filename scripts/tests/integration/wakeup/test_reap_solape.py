"""Candado anti-solape: dos --reap simultáneos sobre el mismo repo (EJEC-RL r2).

Reglas de este archivo:
- Ningún `wait`/`join` sin timeout: si la exclusión falla, el test FALLA en
  segundos (assert explícito), nunca cuelga el gate.
- Sin `time.sleep`: coordinación con threading.Event acotados.
- Rápido: el trabajo real del reap se sustituye por fakes; lo que se prueba
  es el candado de `main` (el `flock` no bloqueante real en `reap.lock`).
- Limpieza garantizada: `suelta` se libera en `addCleanup` para que un fallo
  no deje hilos vivos que contaminen otros tests.
"""
import io
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from contextlib import redirect_stdout
from integracion import salta_en_rapido
from worktree_fixture import lento  # noqa: E402
from unittest.mock import patch

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import importlib.util  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
# P10: se prueba el Reap del nucleo (el adapter solo delega en `relay wake`).
def _cargar_wake():
    _spec_wake = importlib.util.spec_from_file_location("wake_nucleo_cli", str(script("wake")))
    wake = importlib.util.module_from_spec(_spec_wake)
    sys.modules["wake_nucleo_cli"] = wake
    _spec_wake.loader.exec_module(wake)
    return wake


wake = _cargar_wake()
import wakeup.wake_loop as wake_nucleo

TIMEOUT = 10


def _git(repo, *args):
    r = subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True, check=True)
    return r.stdout.strip()


@salta_en_rapido
@lento('git real con worktrees, flock y dos hilos coordinados por eventos acotados')
class DobleReapTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.repo = os.path.join(self.tmp.name, "app")
        os.makedirs(self.repo)
        _git(self.repo, "init", "-q", "-b", "main")
        _git(self.repo, "-c", "user.name=t", "-c", "user.email=t@t",
             "commit", "-q", "--allow-empty", "-m", "c")
        os.makedirs(os.path.join(self.repo, "inbox"))
        self.dentro = threading.Event()
        self.suelta = threading.Event()
        self.addCleanup(self.suelta.set)
        self.entradas = []

    def _trabajo_lento(self, *_a, **_kw):
        self.entradas.append(threading.current_thread().name)
        self.dentro.set()
        self.assertTrue(self.suelta.wait(TIMEOUT),
                        "el primero no fue liberado: posible exclusión rota")
        return ["hecho"]

    def _corre(self, repo, out, idx):
        buf = io.StringIO()
        with redirect_stdout(buf):
            out[idx] = wake.main(["--reap", repo])
        return buf.getvalue()

    def test_dos_reap_simultaneos_solo_uno_trabaja(self):
        salidas = [None, None]
        textos = [None, None]
        with patch.object(wake._vigilar(), "avisar_terminados", side_effect=self._trabajo_lento), \
                patch.object(wake._vigilar(), "reap_borrados", return_value=[]), \
                patch.object(wake._vigilar(), "barrer_forms_colgados", return_value=[]), \
                patch.object(wake._puerto_mod(), "_vigilar_pty", return_value=[]):
            t1 = threading.Thread(target=lambda: textos.__setitem__(
                0, self._corre(self.repo, salidas, 0)), name="primero")
            t1.start()
            try:
                self.assertTrue(self.dentro.wait(TIMEOUT),
                                "el primer reap no entró al trabajo en 10 s")
                t2 = threading.Thread(target=lambda: textos.__setitem__(
                    1, self._corre(self.repo, salidas, 1)), name="segundo")
                t2.start()
                t2.join(TIMEOUT)
                self.assertFalse(t2.is_alive(),
                                 "el segundo reap no terminó en 10 s: la exclusión falló")
                self.assertEqual(salidas[1], 0)
                self.assertIn("otro reap en curso", textos[1])
                self.assertEqual(self.entradas, ["primero"],
                                 f"ambos reaps entraron al trabajo: {self.entradas}")
            finally:
                self.suelta.set()
            t1.join(TIMEOUT)
            self.assertFalse(t1.is_alive(), "el primer reap no terminó tras liberarlo")
            self.assertEqual(salidas[0], 0)

    def test_sin_contencion_el_reap_trabaja(self):
        with patch.object(wake._vigilar(), "avisar_terminados", return_value=["aviso x"]), \
                patch.object(wake._vigilar(), "reap_borrados", return_value=["borrada y"]), \
                patch.object(wake._vigilar(), "barrer_forms_colgados", return_value=[]), \
                patch.object(wake._puerto_mod(), "_vigilar_pty", return_value=[]), \
                redirect_stdout(io.StringIO()) as buf:
            self.assertEqual(wake.main(["--reap", self.repo]), 0)
        self.assertIn("aviso x", buf.getvalue())
        self.assertIn("borrada y", buf.getvalue())

    def _agregar_worktree(self, ruta):
        """Crea el worktree con git real, fuera del cuerpo del test (T1)."""
        return _git(self.repo, "worktree", "add", ruta)

    def _quitar_worktree(self, ruta):
        """Borra el worktree con git real, fuera del cuerpo del test (T1)."""
        return _git(self.repo, "worktree", "remove", "--force", ruta)

    def test_worktrees_del_mismo_repo_comparten_candado(self):
        wt = os.path.join(self.tmp.name, "wt1")
        self._agregar_worktree(wt)
        self.addCleanup(self._quitar_worktree, wt)
        self.assertEqual(wake_nucleo.reap_lock_path(self.repo), wake_nucleo.reap_lock_path(wt))
        tomado = wake_nucleo._reap_try_lock(self.repo)
        self.assertIsNotNone(tomado)
        try:
            self.assertIsNone(wake_nucleo._reap_try_lock(wt),
                              "el worktree no ve el candado del repo")
        finally:
            tomado.close()
        libre = wake_nucleo._reap_try_lock(wt)
        try:
            self.assertIsNotNone(libre)
        finally:
            if libre is not None:
                libre.close()


if __name__ == "__main__":
    unittest.main()
