"""INTEGRAR-SIN-AUTOBLOQUEO: `integrate` no puede tomar `launch_lock` dos veces.

`flock` no es reentrante: `lineas.integrate` tomaba `launch_lock` y, con PR
abierta, llamaba dentro a `registro.register_pr`, que vuelve a tomarlo. El
mismo PID abría dos descriptores del lock y se bloqueaba a sí mismo; entregas,
aperturas de línea y lanzamientos quedaban en cola detrás.

Candado rojo: con el código base, `integrar` de un pedido de línea con PR
abierta se cuelga. El test corre el caso en un SUBPROCESO con timeout para que
el cuelgue no detenga la suite. Con el fix, el push y `register_pr` corren
después de soltar el lock y el subproceso termina en menos de 10 s.

Segundo candado (determinista, sin depender del timeout): un `register_pr` falso
intenta adquirir el MISMO lock con LOCK_NB; si el lock sigue tomado, falla al
instante. Así el patrón se rompe también en un test rápido.
"""
import contextlib
import fcntl
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from worktree import lines as dw_lineas; from worktree import state as dw_nucleo; from worktree import register as dw_registro  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
from integracion import PLAZO_ARRANQUE_HIJO, integracion  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único

BASE = "a" * 40
HEAD = "d" * 40       # cabeza de la línea (integra)
COMMIT = "e" * 40     # commit entregado con gate verde
PR = 211
TIMEOUT = PLAZO_ARRANQUE_HIJO  # el cuelgue lo detecta también el segundo candado, sin timeout


@integracion
@lento("worktree real del fixture (cp -cR)")
class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = base / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir()
        self.gestion = base / "gestion"
        (self.gestion / ".sesiones").mkdir(parents=True)
        self.project = str(base / "app")
        worktree_fixture.init_desde_plantilla(self.project)
        self.addCleanup(worktree_fixture.cleanup, self.project)
        config_local(self.project).write_text(f'gestion = "{self.gestion}"\n')
        self.linea = {"id": "linea-n", "linea": "n", "pm": "PM-test",
                      "project": self.project, "branch": "pm/n", "base": BASE,
                      "gestion": str(self.gestion),
                      "directory": self.project, "status": "open"}
        (self.root / ".lineas" / "n.json").write_text(json.dumps(self.linea))
        self.entry = {"id": "T-1--PM-test--001", "project": self.project,
                      "branch": "dev/T-1", "base": BASE, "gestion": str(self.gestion),
                      "directory": str(base / "wt"), "session": "ses_T-1",
                      "linea": "n", "ticket": "T-1", "pm": "PM-test"}

    def _recibo(self):
        data = {k: self.entry[k] for k in
                ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(status="delivered", commit=COMMIT, linea="n")
        inbox.write_request(str(dw_nucleo.receipt(self.root, self.entry["id"])), data)

    def _git_integrate(self, project, *args):
        if args[:1] == ("rev-parse",) and args[-1] == "HEAD":
            return HEAD
        if args[:1] == ("log",) or args[:1] == ("push",):
            return ""
        raise AssertionError(f"git inesperado: {args}")


@contextlib.contextmanager
def _integrar_con(f, pr, registro):
    """Corre `integrate` con dobles, pero con el `launch_lock` REAL."""
    with contextlib.ExitStack() as pila:
        pila.enter_context(patch.object(dw_lineas, "git", side_effect=f._git_integrate))
        pila.enter_context(patch.object(dw_lineas, "_entry", return_value=f.entry))
        pila.enter_context(patch.object(dw_lineas, "_idle", return_value=None))
        pila.enter_context(patch.object(dw_lineas, "line", return_value=f.linea))
        pila.enter_context(patch.object(dw_lineas, "_commit", return_value=COMMIT))
        pila.enter_context(patch.object(dw_lineas, "_integrar_en_linea", return_value={"head": HEAD}))
        pila.enter_context(patch.object(dw_lineas, "_pr_abierta_de_linea", return_value=pr))
        # LINEA-PR-CERRADA: `integrate` verifica que la PR siga abierta
        # (red); el doble la deja vigente para no lanzar procesos reales.
        pila.enter_context(patch.object(dw_lineas, "_pr_sigue_abierta", return_value=True))
        pila.enter_context(patch.object(dw_registro, "register_pr", side_effect=registro))
        yield


def _proceso(*args, **kwargs):
    """T1: el subproceso lo lanza el helper, no el cuerpo del test."""
    return subprocess.run(*args, **kwargs)


def _child_main():
    """Hijo del timeout: si `register_pr` corre con el lock tomado, se cuelga."""
    f = Fixture("runTest")
    f.setUp()
    f._recibo()

    def falso_registro(root, pedido, numero, sha, *, via_linea=False):
        with inbox.launch_lock(root):   # bloqueante: con el bug nunca adquiere
            pass
        print("REGISTRO OK", flush=True)
        return {}

    try:
        with _integrar_con(f, PR, falso_registro):
            dw_lineas.integrate(f.root, f.entry["id"], "db")
    finally:
        f.doCleanups()


@lento('subproceso Python con launch_lock real y timeout de 8 s')
class IntegrarSinAutobloqueoTest(Fixture):
    @integracion
    def test_integrar_con_pr_abierta_no_se_autobloquea(self):
        """Candado rojo: sin el fix el subproceso vence el timeout."""
        try:
            proc = _proceso(
                [sys.executable, "-m", "integration.worktree.test_integrar_sin_autobloqueo", "--child"],
                cwd=str(Path(__file__).resolve().parents[2]),
                capture_output=True, text=True, timeout=TIMEOUT,
            )
        except subprocess.TimeoutExpired as exc:
            self.fail(f"integrar se autobloqueó: venció el timeout de {TIMEOUT} s ({exc})")
        self.assertEqual(proc.returncode, 0,
                         f"stdout={proc.stdout!r} stderr={proc.stderr!r}")
        self.assertIn("REGISTRO OK", proc.stdout)

    def test_registro_corre_fuera_del_candado(self):
        """Determinista: register_pr ve el lock libre (LOCK_NB no bloquea)."""
        self._recibo()
        lock = os.path.join(self.root, ".lanzar", ".lanzar.lock")
        vistos = []

        def detector(root, pedido, numero, sha, *, via_linea=False):
            with open(lock, "a+") as f:
                try:
                    fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    raise AssertionError("register_pr corrió con launch_lock todavía tomado")
                fcntl.flock(f, fcntl.LOCK_UN)
            vistos.append((pedido, numero, sha, via_linea))
            return {}

        with _integrar_con(self, PR, detector):
            dw_lineas.integrate(self.root, self.entry["id"], "db")
        self.assertEqual(vistos, [(self.entry["id"], PR, HEAD, True)])


if __name__ == "__main__":
    if "--child" in sys.argv:
        _child_main()
    else:
        unittest.main()
