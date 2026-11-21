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

# Protocolo de tests (dueño 2026-11-20): un test UNITARIO no lanza procesos
# reales (git, node, CLI). Solo lo marcado con `integracion` puede hacerlo; el
# resto falla en el acto, así un test lento no entra sin declararse. Las clases
# que ya lo hacían quedan en `procesos_permitidos.txt`, una lista que solo se
# achica. Presupuestos: 0,5 s por unitario (aviso), 10 s por test (aviso, arriba).
# `SCRUM_TEST_CENSO=<archivo>` anota las clases en vez de fallar (para medir).
import subprocess as _procesos

_PRESUPUESTO_UNITARIO_S = 0.5
_unitarios_lentos = []
_actual = {"id": None, "integracion": False}
_ruta_permitidos = os.path.join(os.path.dirname(os.path.abspath(__file__)), "procesos_permitidos.txt")
try:
    with open(_ruta_permitidos, encoding="utf-8") as _f:
        _PERMITIDOS = {l.strip() for l in _f if l.strip() and not l.startswith("#")}
except FileNotFoundError:
    _PERMITIDOS = set()
_CENSO = os.environ.get("SCRUM_TEST_CENSO")
_popen_original = _procesos.Popen.__init__


def _popen_vigilado(self, *args, **kwargs):
    test = _actual["id"]
    if test and not _actual["integracion"]:
        clase = test.rsplit(".", 1)[0]
        if clase not in _PERMITIDOS:
            if _CENSO:
                with open(_CENSO, "a", encoding="utf-8") as f:
                    f.write(clase + "\n")
            else:
                orden = args[0] if args else kwargs.get("args")
                raise AssertionError(
                    f"[protocolo-tests] {test} es unitario y lanzó un proceso real ({orden!r}): "
                    "márcalo con @integracion (scripts/tests/integracion.py) o usa un doble")
    return _popen_original(self, *args, **kwargs)


if _procesos.Popen.__init__ is _popen_original:
    _procesos.Popen.__init__ = _popen_vigilado


def _ahora():
    return _tiempo.monotonic()


_run_original = _pruebas.TestCase.run


def _es_integracion(caso) -> bool:
    metodo = getattr(caso, caso._testMethodName, None)
    return bool(getattr(type(caso), "_integracion", False) or getattr(metodo, "_integracion", False))


def _run_con_tope(self, result=None):
    _actual["id"], _actual["integracion"] = self.id(), _es_integracion(self)
    inicio = _ahora()
    try:
        _run_original(self, result)
    finally:
        _actual["id"] = None
    try:
        segundos = _ahora() - inicio
    except Exception:
        return
    if segundos > _TOPE_POR_TEST_S:
        _excesos_tope.append((self.id(), round(segundos, 3)))
    elif not _actual["integracion"] and segundos > _PRESUPUESTO_UNITARIO_S:
        _unitarios_lentos.append((self.id(), round(segundos, 3)))


if _pruebas.TestCase.run is _run_original:
    _pruebas.TestCase.run = _run_con_tope


def _resumen_tope():
    if _excesos_tope:
        detalle = ", ".join(f"{i} ({s} s)" for i, s in sorted(_excesos_tope))
        print(f"[tope-por-test] {len(_excesos_tope)} tests sobre "
              f"{_TOPE_POR_TEST_S} s: {detalle}")
    else:
        print(f"[tope-por-test] ningún test sobre {_TOPE_POR_TEST_S} s")
    if _unitarios_lentos:
        print(f"[presupuesto-unitario] {len(_unitarios_lentos)} unitarios sobre "
              f"{_PRESUPUESTO_UNITARIO_S} s: "
              + ", ".join(f"{i} ({s} s)" for i, s in sorted(_unitarios_lentos)[:20]))


atexit.register(_resumen_tope)

# Semáforo QTEST-6 paso 7 (dueño vía claude M-901), anidación P7-R2:
# tope de suites completas con un solo punto de entrada. Guard: la suite
# completa (`discover` sin `-p`/`-k`, sea del gate o lanzada a mano) reclama
# su cupo con `reclamar_para_suite`. La hija explícita del gate (marca
# `SCRUM_SUITE_HIJA` que `_correr_en_temporal` inyecta solo en el entorno
# del hijo) reusa el cupo del padre sin pedir otro; cualquier otra suite
# anidada cuenta el suyo aunque el entorno traiga `SCRUM_SUITE_SLOT`
# espurio. Corridas con filtro (`-p` de un archivo, M-909) no piden cupo:
# iterar sobre el archivo tocado no espera.
import sys as _sys

_sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import suite_semaforo as _semaforo

_modo_cupo, _indice_cupo, _espera_cupo = _semaforo.reclamar_para_suite(_sys.argv)

if _modo_cupo == "nuevo":
    print(f"[semaforo-suites] cupo {_indice_cupo + 1}/{_semaforo.TOPE_SUITES} "
          f"tras espera {round(_espera_cupo, 2)} s")
elif _modo_cupo == "heredado":
    print(f"[semaforo-suites] cupo heredado del gate ({_indice_cupo + 1}/"
          f"{_semaforo.TOPE_SUITES})")

if _modo_cupo is not None:
    atexit.register(_semaforo.soltar_reclamo)
