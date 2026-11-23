"""Semaforo de suites completas (QTEST-6 paso 7, dueno via claude M-901).

TOPE_SUITES = 3 vive aqui y solo aqui: es el unico punto de entrada del tope.
Ni `dev_worktree.py` ni `scripts/tests/__init__.py` definen su propio numero;
ambos importan este modulo.

El candado global de `_tomar_candado` dejaba pasar una sola suite y solo para
los gates de `dev_worktree.py`; los agentes lanzaban suites a mano por fuera
(11:44: carga 26, 5 a 7 `unittest discover` simultaneos en 10 nucleos). Este
semáforo deja pasar hasta TOPE_SUITES suites a la vez, venga del gate o de
una suite lanzada a mano: ambos caminos adquieren el mismo cupo.

Un cupo por proceso (P7-R2: sin fuga por entorno): el cupo retenido vive en
la pila de este proceso (`_PILA`), nunca en `os.environ`. `con_cupo` anidado
en el mismo proceso reusa el cupo (espera 0.0) sin mirar el entorno; una
suite lanzada dentro de un proceso con cupo que NO es hija del gate ve el
entorno limpio y cuenta su propio cupo (o espera). El hijo del gate solo
hereda cupo cuando el gate lo pasa explicitamente: `_correr_en_temporal`
inyecta `SCRUM_SUITE_SLOT` + `SCRUM_SUITE_HIJA` en el entorno del hijo (y
nada mas), y el guard del hijo (`reclamar_para_suite`) consume esa marca de
un solo uso: no pide otro cupo, no libera el del padre, y lo borra de su
propio entorno para que las suites mas profundas vuelvan a contar.
Sin la marca, `SCRUM_SUITE_SLOT` heredado a ciegas se ignora (era el rojo
de P7: dos suites anidadas compartian un cupo sin contarse).
"""
import contextlib
import fcntl
import os
import tempfile
import time
from pathlib import Path
from uuid import uuid4

TOPE_SUITES = 2  # dueño 2026-11-20: 2 suites completas a la vez. Cambiarlo aqui basta.
SLOT_ENV = "SCRUM_SUITE_SLOT"
HIJO_ENV = "SCRUM_SUITE_HIJA"  # P7-R2: marca explicita hija-del-gate, de un solo uso
DIR_ENV = "SCRUM_SUITES_DIR"  # solo tests: aisla el semaforo sin tocar /tmp

# Pila del proceso: [(indice, propio, directorio)]. `propio` dice si este
# proceso tomo el cupo (y debe liberarlo) o si lo heredo del gate (el padre
# lo libera). `directorio` es el `_directorio()` vigente al tomarlo: un
# `con_cupo` con directorio explicito distinto cuenta su propio cupo en vez
# de reusar el de la pila (P7-R3: era el rojo del gate anidado, que reusaba
# el cupo externo sin publicar `cupo-*` en su propio directorio).
_PILA: list = []


def _directorio() -> str:
    base = os.environ.get(DIR_ENV) or os.path.join(tempfile.gettempdir(), "suites-semaforo")
    os.makedirs(base, exist_ok=True)
    return base


def _ruta(indice: int, directorio: str | None = None) -> str:
    return os.path.join(directorio or _directorio(), f"cupo-{indice}")


def _pid_ruta(ruta: str) -> str:
    return os.path.join(ruta, "pid")


def _vivo(pid: int) -> bool:
    if pid == os.getpid():
        return True
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def _dueno_de(indice: int, directorio: str | None = None) -> int:
    try:
        with open(_pid_ruta(_ruta(indice, directorio)), encoding="utf-8") as f:
            return int(f.read().strip())
    except (OSError, ValueError):
        return 0


def _tomar(ruta: str) -> bool:
    """True si este proceso se quedo con el cupo de `ruta` (mkdir atomico)."""
    try:
        os.mkdir(ruta)
    except FileExistsError:
        pass
    else:
        try:
            with open(_pid_ruta(ruta), "w", encoding="utf-8") as f:
                f.write(str(os.getpid()))
        except OSError:
            pass
        return True
    try:
        with open(_pid_ruta(ruta), encoding="utf-8") as f:
            dueno = int(f.read().strip())
    except (OSError, ValueError):
        dueno = 0
    if dueno == os.getpid():
        # Un cupo por proceso: el que ya retiene uno no toma otro (con_cupo
        # anidado reusa la pila sin pedir).
        return False
    if dueno and _vivo(dueno):
        return False
    # El turno protege la recuperación del cupo huérfano frente a otros intentos.
    try:
        os.remove(_pid_ruta(ruta))
    except OSError:
        pass
    try:
        os.rmdir(ruta)
    except OSError:
        return False
    return _tomar(ruta)


@contextlib.contextmanager
def _turno(directorio: str | None = None):
    """Serializa marcas y cambios de cupo, solo durante la decisión de admisión."""
    base = Path(directorio or _directorio())
    with (base / ".turno").open("a") as candado:
        fcntl.flock(candado, fcntl.LOCK_EX)
        yield base


def intentar() -> int | None:
    """Toma un cupo libre si no espera un bug."""
    return _intentar()


def _intentar(marca_propia: Path | None = None) -> int | None:
    with _turno() as directorio:
        hay_bug = False
        for marca in directorio.glob("espera-bug-*"):
            pid = marca.name.split("-")[2]
            if pid.isdecimal() and len(pid) <= 10 and 0 < int(pid) <= 2**31 - 1 and _vivo(int(pid)):
                hay_bug = True
            else:
                marca.unlink(missing_ok=True)
        if hay_bug and marca_propia is None:
            return None
        for indice in range(TOPE_SUITES):
            if _tomar(_ruta(indice)):
                if marca_propia is not None:
                    marca_propia.unlink()
                return indice
        return None


def adquirir(intervalo: float = 0.2, *, preferente: bool = False) -> tuple:
    """Bloquea hasta conseguir cupo; devuelve (indice, espera_s)."""
    inicio = time.monotonic()
    marca = None
    try:
        if preferente:
            with _turno() as directorio:
                marca = directorio / f"espera-bug-{os.getpid()}-{uuid4().hex}"
                marca.touch(exist_ok=False)
        while True:
            indice = _intentar(marca)
            if indice is not None:
                marca = None
                return indice, time.monotonic() - inicio
            time.sleep(intervalo)
    finally:
        if marca is not None:
            with _turno():
                marca.unlink(missing_ok=True)


def liberar(indice: int, directorio: str | None = None) -> None:
    """Suelta el cupo propio en `directorio` (el de origen, no el vigente).

    Tras el aislamiento de tests, `SCRUM_SUITES_DIR` cambia después de tomar
    el cupo: soltar con `_directorio()` vigente dejaría el `cupo-N` real
    huérfano. El llamador que tomó el cupo conoce su directorio y lo pasa.
    """
    try:
        with _turno(directorio):
            if _dueno_de(indice, directorio) == os.getpid():
                ruta = _ruta(indice, directorio)
                os.remove(_pid_ruta(ruta))
                os.rmdir(ruta)
    except OSError:
        pass


def cupo_actual() -> int | None:
    """Indice del cupo retenido para el directorio vigente, o None si no hay."""
    actual = _directorio()
    for indice, _propio, directorio in reversed(_PILA):
        if directorio == actual:
            return indice
    return None


@contextlib.contextmanager
def con_cupo(*, preferente: bool = False):
    """Un cupo por proceso y directorio: anidado reusa solo el mismo directorio.

    Si la pila ya trae un cupo para el `_directorio()` vigente, lo reusa y
    espera 0.0; con un directorio explicito distinto cuenta su propio cupo
    (o espera), sin mirar ni tocar `os.environ`: un `SCRUM_SUITE_SLOT`
    heredado a ciegas no cuenta como cupo (P7-R2). El hijo del gate entra
    por el guard (`reclamar_para_suite`), no por aqui.
    """
    directorio = _directorio()
    if any(d == directorio for (_, _, d) in _PILA):
        yield 0.0
        return
    indice, espera = adquirir(preferente=preferente)
    _PILA.append((indice, True, directorio))
    try:
        yield espera
    finally:
        for posicion in range(len(_PILA) - 1, -1, -1):
            if _PILA[posicion] == (indice, True, directorio):
                del _PILA[posicion]
                break
        liberar(indice, directorio)


def reclamar_para_suite(argv, entorno=None):
    """Guard de suite completa: (modo, indice, espera_s).

    `modo` es "nuevo" (este proceso tomo cupo y debe soltarlo con
    `soltar_reclamo`), "heredado" (hija explicita del gate: reusa el cupo
    del padre sin pedir ni soltar) o None (no es suite completa: `-p`/`-k`
    de un archivo, M-909, no pide cupo). Solo la marca explicita
    (`HIJO_ENV` + `SLOT_ENV` con dueno vivo distinto de este proceso) da
    "heredado", y se consume del entorno al usarla (un solo uso: las
    suites mas profundas vuelven a contar). Un `SLOT_ENV` suelto sin marca
    se ignora y se deja intacto.
    """
    if not es_suite_completa(argv):
        return None, None, 0.0
    if entorno is None:
        entorno = os.environ
    marca = entorno.get(HIJO_ENV)
    crudo = entorno.get(SLOT_ENV)
    try:
        indice = int(crudo) if crudo is not None else -1
    except (TypeError, ValueError):
        indice = -1
    if marca is not None and 0 <= indice < TOPE_SUITES:
        dueno = _dueno_de(indice)
        if dueno and dueno != os.getpid() and _vivo(dueno):
            for clave in (HIJO_ENV, SLOT_ENV):
                try:
                    del entorno[clave]
                except KeyError:
                    pass
            _PILA.append((indice, False, _directorio()))
            return "heredado", indice, 0.0
    indice, espera = adquirir()
    _PILA.append((indice, True, _directorio()))
    return "nuevo", indice, espera


def soltar_reclamo() -> None:
    """Suelta el reclamo del guard; el heredado no libera el cupo del padre."""
    if not _PILA:
        return
    indice, propio, directorio = _PILA.pop()
    if propio:
        liberar(indice, directorio)


def es_suite_completa(argv) -> bool:
    """True si `argv` es una corrida completa sin filtro por archivo.

    La suite completa es `python3 -m unittest discover -s scripts/tests`
    (el gate de .scrum.toml y las lanzadas a mano); con `-p`/`-k` es un
    archivo o un filtro y no pide cupo (M-909: iterar sobre el archivo
    tocado no espera al semaforo).
    """
    args = list(argv)[1:]
    return "discover" in args and "-p" not in args and "-k" not in args
