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

# Candado QTEST-6 paso 5 (2026-11-20): ningún test individual sobre 10 s
# (valor fijado por el dueño). unittest no mide tiempos, así que este
# chokepoint (la misma lógica única que el paso 1) envuelve TestCase.run:
# mide cada test y anota los que superan el presupuesto. Es aviso, no rojo
# (precedente POLITICA-TESTS v1 "solo avisa"): el tiempo pared depende de la
# carga de la máquina (QTEST-6: 18,2 s bajo carga 16-20 en un test del R2 en
# curso), y un rojo detendría a lanes ajenos. El resumen sale al final de la
# corrida como `[tope-por-test]`; el PM lo verifica con grep igual que
# `--durations`. test_tope_por_test.py trae el candado del mecanismo con
# reloj simulado (sin dormir 10 s).
import time as _tiempo
import unittest as _pruebas

_TOPE_POR_TEST_S = 10
_excesos_tope = []


def _ahora():
    return _tiempo.monotonic()


_run_original = _pruebas.TestCase.run


def _run_con_tope(self, result=None):
    inicio = _ahora()
    _run_original(self, result)
    try:
        segundos = _ahora() - inicio
    except Exception:
        return
    if segundos > _TOPE_POR_TEST_S:
        _excesos_tope.append((self.id(), round(segundos, 3)))


if _pruebas.TestCase.run is _run_original:
    _pruebas.TestCase.run = _run_con_tope


def _resumen_tope():
    if _excesos_tope:
        detalle = ", ".join(f"{i} ({s} s)" for i, s in sorted(_excesos_tope))
        print(f"[tope-por-test] {len(_excesos_tope)} tests sobre "
              f"{_TOPE_POR_TEST_S} s: {detalle}")
    else:
        print(f"[tope-por-test] ningún test sobre {_TOPE_POR_TEST_S} s")


atexit.register(_resumen_tope)
