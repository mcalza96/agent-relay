"""Guard de la suite (SUITE-UNA-VEZ, dueño M-121/M-122): la corre solo el
gate, una vez por arbol. Sin la marca `TURNO_HIJO_ENV`, `reclamar_turno_con_salida`
sale duro con el mensaje que enseña. `-k` y pocos módulos son acotados; `-p` con
patrón ancho es suite completa. Lo que corre dentro de los tests usa el temporal.
"""
import atexit
import os
import shutil
import tempfile

# RUST-22 R3: el puente no tiene respaldo Python y solo ese binario se permite
# en los tests unitarios (patrón RUST-02). GATE-CPU-DOBLE: importar NUNCA
# compila; el gate compila una vez por árbol ANTES de repartir los 4 workers y
# aquí solo se verifica que el binario esté. Sin él, el mensaje es el claro de
# `rust_puente`, no un test roto a medias.
from .binario_relay import BINARIO as _BINARIO_PUENTE, verificar_binario as _verificar_binario
_verificar_binario()

# TESTS-SIN-CARGA: el puente del cronómetro del gate (sitecustomize por
# PYTHONPATH) ya envolvió TestCase.run en ESTE proceso antes de importar el
# paquete; sus variables no deben llegar a los subprocesos que lanzan los tests
# (fixtures, unittest anidado), que las heredaban y fallaban solo dentro del
# gate. Un solo punto: se quitan del entorno del proceso de la suite.
_PUENTE = ("SCRUM_TEST_CRONOMETRO_INSTALADO", "SCRUM_TEST_DURACIONES",
           "SCRUM_TEST_FUENTE_CRONOMETRO")
if os.environ.get("SCRUM_TEST_FUENTE_CRONOMETRO"):
    _rutas = [r for r in os.environ.get("PYTHONPATH", "").split(os.pathsep)
              if r and not os.path.isfile(os.path.join(r, "sitecustomize.py"))]
    if _rutas:
        os.environ["PYTHONPATH"] = os.pathsep.join(_rutas)
    else:
        os.environ.pop("PYTHONPATH", None)
for _variable in _PUENTE:
    os.environ.pop(_variable, None)

# SUITE-SIN-GESTION-REAL: un solo chokepoint para la gestion que ven los
# tests. `roles.po()` sin `base` ancla en `gestion.raiz_gestion(repo)` del
# checkout que contiene este paquete; ahi es donde la instalacion de la
# maquina filtra su config. Fijar SCRUM_GESTION en el proceso entero no sirve:
# la variable gana tambien a los .scrum.toml temporales de cada fixture y
# rompe a test_dev_worktree, test_pr_watch, etc. (medido: 99 errores).
# Se intercepta la resolucion SOLO para el repo bajo prueba y se devuelve un
# directorio vacio. Los demas repos siguen resolviendo normalmente; si un
# test cambia la variable para apuntar su propio temporal (test_po_retiro,
# test_config_en_temporal_propia_si_se_lee), se respeta. Se limpia al salir.
import core.config as _gestion
# LANZAR-NOMBRE-UNICO: `adapters/opencode/lanzar.py` se llama igual que el núcleo.
# Producción lo carga por ruta con otro nombre (`puerto_opencode_lanzar`), pero
# los tests que anteponen `adapters/opencode` al sys.path y luego hacen
# `import lanzar` recibían el adapter según el orden de carga, y rompían a todos
# los módulos siguientes (186 fallos con un orden distinto al del discover).
# Ningún test usa el adapter por ese nombre: el núcleo queda fijado aquí, antes
# de cualquier módulo de test.
import launcher.launch as _lanzar_nucleo  # noqa: F401
from unittest import mock as _mock  # import arriba: _sin_unittest() saca `unittest` de sys.modules

_REPO_CODIGO = os.path.realpath(os.path.dirname(os.path.dirname(
    os.path.dirname(os.path.abspath(__file__)))))  # raíz del checkout bajo prueba
_GESTION_TESTS = tempfile.mkdtemp(prefix="gestion-tests-")

# SUITE-SIN-GESTION-SUBPROCESO: el parche de arriba solo alcanza a este
# proceso. Los `python3 scripts/*.py` que lanza el guard JS (roles.py,
# relay.py inbox relevada) son procesos nuevos: no importan este paquete,
# pero heredan el entorno. Estas dos variables (distintas de SCRUM_GESTION,
# que rompió 99 tests en la PR 329) les dicen a `gestion.raiz_gestion` cuál
# es el repo bajo prueba y su gestión aislada. Un test que fija su propio
# SCRUM_GESTION sigue ganando: `raiz_gestion` solo consulta esto si la
# variable de gestión está vacía.
os.environ[_gestion.TEST_REPO_ENV] = _REPO_CODIGO
os.environ[_gestion.TEST_GESTION_ENV] = _GESTION_TESTS

# TESTS-SIN-CARGA (M-418, G-398/G-385): el MISMO chokepoint que install. La
# skill instalada del usuario no decide el veredicto de la suite: `relay` la lee
# (los 7 tests de la enmienda M-418) y `gate_cola._head_skill_instalada` compara
# su HEAD en cada `avanzar` (FONDO-RECARGA). Si otro gate la actualiza a mitad de
# suite, `avanzar` devuelve `[]` sin drenar: `hechos == []`, `pico 0`, y el gate
# anidado del fixture sale en rojo. HOME temporal y SCRUM_SKILL = directorio
# aislado NO git (como en test_guard), fijados antes de importar `gate_cola` más
# abajo. No se apunta al checkout bajo prueba: relay compara ese HEAD con
# origin/main y, en cuanto main avanza, lo bloquea como «skill atrasada». Un
# directorio sin git hace que la comparación best-effort se abstenga; el código
# que corre sigue siendo el del checkout. Un solo punto para todos los tests.
_HOME_TESTS = tempfile.mkdtemp(prefix="home-tests-")
os.makedirs(os.path.join(_HOME_TESTS, ".codex"), exist_ok=True)  # codex_home() abre ~/.codex/wake-exec.log
_SKILL_TESTS = os.path.join(_HOME_TESTS, "skill")
os.makedirs(_SKILL_TESTS, exist_ok=True)
os.environ["HOME"] = _HOME_TESTS
os.environ["SCRUM_SKILL"] = _SKILL_TESTS
# RUST-56 R2: that isolated skill has no `bin/`, and a packaged `relay.pyz`
# child (temp dist dir, no `target/`) would find no binary for the bridge. One
# chokepoint hands every child the binary the suite already verified.
os.environ["AGENT_RELAY_BIN"] = str(_BINARIO_PUENTE)


def _env_gestion():
    return ((os.environ.get(_gestion.ENV_VAR) or "").strip(),
            (os.environ.get("GESTION") or "").strip())


_ENV_ARRANQUE = _env_gestion()
_raiz_gestion_original = _gestion.raiz_gestion


def _raiz_gestion_en_tests(repo):
    actual = _env_gestion()
    # El env que venia del exterior es el que hay que ignorar: es la config
    # de la gestion instalada. Los tests que cambian la variable apuntan a su
    # propio temporal y se respeta (test_po_retiro, test_gestion, etc.).
    if actual == _ENV_ARRANQUE or actual == ("", ""):
        if os.path.realpath(os.path.abspath(repo)) == _REPO_CODIGO:
            return _GESTION_TESTS
        # Otros repos: resuelven su .scrum.toml / metadata sin el env exterior.
        with _mock.patch.dict(os.environ, {_gestion.ENV_VAR: "", "GESTION": ""}):
            return _raiz_gestion_original(repo)
    return _raiz_gestion_original(repo)


_gestion.raiz_gestion = _raiz_gestion_en_tests

# Los tests importan `integracion` y los modulos de scripts sin importar el
# orden de discovery: ambos dirs van al path aqui, en un solo lugar.
import sys as _sys
_sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
_sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

# ESTRUCTURA-ENTRADA-UNICA: los puentes de la raíz de scripts/ se retiraron. Los
# tests que importan o parchan un módulo por su nombre viejo (`install`,
# `inbox`, `gate_cola`...) lo alcanzan por un solo resolvedor aquí (punto único,
# solo en tests), con la tabla de `core.layout`: el nombre viejo ES el módulo
# nuevo, así `mock.patch("inbox.x")` parcha la implementación real.
import importlib as _importlib
import importlib.abc as _iabc
import importlib.util as _iutil
from core import layout as _layout


# Los que siguen siendo archivo en scripts/ (relay.py, harness.py...) ganan.
_SCRIPTS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
_REALES = {n for n in _layout.MODULES
           if os.path.exists(os.path.join(_SCRIPTS, n + ".py"))
           or os.path.exists(os.path.join(_SCRIPTS, n, "__init__.py"))}


class _AliasViejo(_iabc.MetaPathFinder, _iabc.Loader):
    def find_spec(self, nombre, path=None, target=None):
        destino = _layout.MODULES.get(nombre) if "." not in nombre else None
        if destino is None or nombre in _REALES:
            return None
        return _iutil.spec_from_loader(nombre, self)

    def create_module(self, spec):
        paquete, modulo = _layout.MODULES[spec.name]
        return _importlib.import_module(f"{paquete}.{modulo}")

    def exec_module(self, module):
        return None


if not any(isinstance(f, _AliasViejo) for f in _sys.meta_path):
    _sys.meta_path.insert(0, _AliasViejo())


def _limpiar() -> None:
    os.environ.pop(_gestion.TEST_REPO_ENV, None)
    os.environ.pop(_gestion.TEST_GESTION_ENV, None)
    shutil.rmtree(_GESTION_TESTS, ignore_errors=True)
    shutil.rmtree(_HOME_TESTS, ignore_errors=True)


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

# Presupuesto del conjunto de candados globales (los módulos con `CANDADO_GLOBAL = True`,
# que el gate incremental corre siempre): decisión del dueño, 2026-11-21. Solo se sube con su
# OK. Se acumula en la misma corrida (sin re-correrlos) y es aviso, no rojo, por la carga.
TOPE_GLOBALES_S = 10.0
_tiempo_globales = {}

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
# MEDIR-PROCESOS: mismo chokepoint, ahora también censo de procesos por test.
_procesos_por_test = {}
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
    if test:
        _procesos_por_test[test] = _procesos_por_test.get(test, 0) + 1
    if test and not _actual["integracion"]:
        clase = test.rsplit(".", 1)[0]
        # PROTOCOLO-ID: invocado como paquete el id trae `tests.` y no calza
        # con la lista histórica (`modulo.Clase`). Se quita solo ese prefijo
        # aquí, en el punto de comparación; la lista no se toca.
        if clase.startswith("tests."):
            clase = clase[len("tests."):]
        # PUENTE-DOBLE-UNITARIOS (M-2918): ningún binario se permite en un
        # unitario, ni siquiera el del puente. Los unitarios usan el doble
        # común de `puente_doble` (instalado abajo); solo lo marcado con
        # @integracion lanza el binario real.
        orden = args[0] if args else kwargs.get("args")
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
    modulo = _sys.modules.get(type(self).__module__)
    if getattr(modulo, "CANDADO_GLOBAL", False) is True:
        _tiempo_globales[modulo.__name__] = _tiempo_globales.get(modulo.__name__, 0.0) + segundos
    if segundos > _TOPE_POR_TEST_S:
        _excesos_tope.append((self.id(), round(segundos, 3)))
    elif not _actual["integracion"] and segundos > _PRESUPUESTO_UNITARIO_S:
        _unitarios_lentos.append((self.id(), round(segundos, 3)))


if _pruebas.TestCase.run is _run_original:
    _pruebas.TestCase.run = _run_con_tope

# PUENTE-DOBLE-UNITARIOS (M-2918): en los tests unitarios el puente no lanza
# el binario real. Un solo punto: `llamar` se envuelve aquí y, cuando el test
# en curso es unitario (no marcado con @integracion), proyecta con el doble
# común de `puente_doble` en vez de spawnear `target/*/relay`. Con un
# `release` presente el resultado es el mismo (M-2918: ya no depende de qué
# binario resolvió `_binario`). Integración y producción siguen por el real.
import core.rust_puente as _puente

_real_llamar = _puente.llamar


# TESTS-DISK-PROBE: no test reads the machine's real disk or memory. With
# under 20 GB free the probe denied every launch and 38 launcher tests went
# red on every gate (G-2882, G-2883). Guard tests pass explicit resources.
_RECURSOS_HOLGADOS = {"disco_libre_gb": 1.0e6, "memoria_baja": False}


def _llamar_con_doble(subcomando, carga, **opciones):
    from .puente_doble import SUBCOMANDOS as _doblados, proyectar as _proyectar
    if _actual["id"] is not None and isinstance(carga, dict) \
            and carga.get("op") == "cupo.puede_lanzar":
        carga = {**_RECURSOS_HOLGADOS, **carga}
    if _actual["id"] is not None and not _actual["integracion"] \
            and subcomando in _doblados:
        return _proyectar(subcomando, carga, _puente._binario())
    return _real_llamar(subcomando, carga, **opciones)


if getattr(_puente.llamar, "_doble_unitarios", False) is not True:
    _puente.llamar = _llamar_con_doble
    _llamar_con_doble._doble_unitarios = True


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


def _linea_globales(tiempos, tope=None):
    """`[presupuesto-globales] ...` para {módulo: segundos}, o None si no corrió ninguno."""
    if not tiempos:
        return None
    tope = TOPE_GLOBALES_S if tope is None else tope
    total = sum(tiempos.values())
    if total <= tope:
        return f"[presupuesto-globales] {total:.1f} s de {tope:.1f} s"
    lentos = sorted(tiempos.items(), key=lambda kv: -kv[1])[:3]
    return (f"[presupuesto-globales] {total:.1f} s supera {tope:.1f} s: "
            + ", ".join(f"{m} ({t:.1f} s)" for m, t in lentos))


def _resumen_globales():
    linea = _linea_globales(_tiempo_globales)
    if linea:
        print(linea)


def _linea_procesos(conteos, tope=10):
    """`[presupuesto-procesos] top 10 tests por procesos (N)`; None si no hubo procesos.

    N es el total de procesos del censo; el detalle ordena por procesos y recorta
    a `tope`. Es solo aviso, igual que `[presupuesto-unitario]`.
    """
    if not conteos:
        return None
    total = sum(conteos.values())
    ordenados = sorted(conteos.items(), key=lambda kv: -kv[1])[:tope]
    return (f"[presupuesto-procesos] top 10 tests por procesos ({total}): "
            + ", ".join(f"{i} ({n})" for i, n in ordenados))


def _resumen_procesos():
    linea = _linea_procesos(_procesos_por_test)
    if linea:
        print(linea)


atexit.register(_resumen_tope)
atexit.register(_resumen_globales)
atexit.register(_resumen_procesos)

import gate.queue as _guard

_guard.reclamar_turno_con_salida(_sys.argv)
