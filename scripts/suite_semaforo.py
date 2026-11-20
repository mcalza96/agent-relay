"""Semaforo de suites completas (QTEST-6 paso 7, dueno via claude M-901).

TOPE_SUITES = 3 vive aqui y solo aqui: es el unico punto de entrada del tope.
Ni `dev_worktree.py` ni `scripts/tests/__init__.py` definen su propio numero;
ambos importan este modulo.

El candado global de `_tomar_candado` dejaba pasar una sola suite y solo para
los gates de `dev_worktree.py`; los agentes lanzaban suites a mano por fuera
(11:44: carga 26, 5 a 7 `unittest discover` simultaneos en 10 nucleos). Este
semáforo deja pasar hasta TOPE_SUITES suites a la vez, venga del gate o de
una suite lanzada a mano: ambos caminos adquieren el mismo cupo.

Un cupo por proceso: el proceso que adquiere publica `SCRUM_SUITE_SLOT` en su
entorno y sus hijos (el `sh -c` del gate, que corre otro discover completo)
lo heredan y no piden otro. Sin esto, un gate contaria doble y 3 suites a mano
corriendo un gate cada una se bloquearian para siempre (cada una retiene 1 y
espera otro: 6 pedidos sobre 3 cupos).
"""
import contextlib
import os
import tempfile
import time

TOPE_SUITES = 3  # dueno: 3 suites completas a la vez (M-901). Cambiarlo aqui basta.
SLOT_ENV = "SCRUM_SUITE_SLOT"
DIR_ENV = "SCRUM_SUITES_DIR"  # solo tests: aisla el semaforo sin tocar /tmp


def _directorio() -> str:
    base = os.environ.get(DIR_ENV) or os.path.join(tempfile.gettempdir(), "suites-semaforo")
    os.makedirs(base, exist_ok=True)
    return base


def _ruta(indice: int) -> str:
    return os.path.join(_directorio(), f"cupo-{indice}")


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
        # publica SCRUM_SUITE_SLOT y los anidados lo heredan sin pedir).
        return False
    if dueno and _vivo(dueno):
        return False
    # Huerfano (dueno muerto o pid sin escribir): se recupera, igual que el
    # candado global. Solo el que lo vio huerfano lo borra.
    try:
        os.remove(_pid_ruta(ruta))
    except OSError:
        pass
    try:
        os.rmdir(ruta)
    except OSError:
        return False
    return _tomar(ruta)


def intentar() -> int | None:
    """Un cupo libre ahora mismo, o None si los TOPE_SUITES estan ocupados."""
    for indice in range(TOPE_SUITES):
        if _tomar(_ruta(indice)):
            return indice
    return None


def adquirir(intervalo: float = 0.2) -> tuple:
    """Bloquea hasta conseguir cupo; devuelve (indice, espera_s)."""
    inicio = time.monotonic()
    while True:
        indice = intentar()
        if indice is not None:
            return indice, time.monotonic() - inicio
        time.sleep(intervalo)


def liberar(indice: int) -> None:
    """Suelta el cupo; best-effort, nunca lanza."""
    ruta = _ruta(indice)
    try:
        with open(_pid_ruta(ruta), encoding="utf-8") as f:
            propio = f.read().strip() == str(os.getpid())
    except (OSError, ValueError):
        propio = False
    if propio:
        try:
            os.remove(_pid_ruta(ruta))
        except OSError:
            pass
    try:
        os.rmdir(ruta)
    except OSError:
        pass


@contextlib.contextmanager
def con_cupo():
    """Un cupo por proceso: con SLOT heredado no pide otro y espera 0.0."""
    if SLOT_ENV in os.environ:
        yield 0.0
        return
    indice, espera = adquirir()
    os.environ[SLOT_ENV] = str(indice)
    try:
        yield espera
    finally:
        del os.environ[SLOT_ENV]
        liberar(indice)


def es_suite_completa(argv) -> bool:
    """True si `argv` es una corrida completa sin filtro por archivo.

    La suite completa es `python3 -m unittest discover -s scripts/tests`
    (el gate de .scrum.toml y las lanzadas a mano); con `-p`/`-k` es un
    archivo o un filtro y no pide cupo (M-909: iterar sobre el archivo
    tocado no espera al semaforo).
    """
    args = list(argv)[1:]
    return "discover" in args and "-p" not in args and "-k" not in args
