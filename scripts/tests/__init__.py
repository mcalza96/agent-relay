"""Aislamiento del candado global para toda la suite (QTEST-6 paso 1).

Fija VERIFICAR_COMMIT_LOCK_DIR a un tempdir propio de este proceso para que
ningun test vea el candado global de maquina (/private/tmp/verificar-commit.lock,
GATE_LOCK en scripts/dev_worktree.py). Sin esto, un test que corre gate() duerme
de a 5 s en _tomar_candado() si otro gate o suite en la misma maquina tiene el
candado tomado (asi salio el outlier de 397 s de la medicion de claude).

Comportamiento identico salvo el aislamiento: los tests que fijan su propio
VERIFICAR_COMMIT_LOCK_DIR con patch.dict (test_dev_worktree.py, test_gate_cache.py,
test_rojo_sin_fix.py) lo siguen haciendo despues del import y no se ven afectados.
"""
import atexit
import os
import shutil
import tempfile

_LOCK_DIR = tempfile.mkdtemp(prefix="verificar-commit-tests-")
open(os.path.join(_LOCK_DIR, "pid"), "w", encoding="utf-8").write(str(os.getpid()))
os.environ["VERIFICAR_COMMIT_LOCK_DIR"] = _LOCK_DIR


def _limpiar() -> None:
    shutil.rmtree(_LOCK_DIR, ignore_errors=True)


atexit.register(_limpiar)
