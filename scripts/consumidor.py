"""El evento despierta a su consumidor aunque llegue mientras trabaja."""
from __future__ import annotations
import contextlib, fcntl, os, subprocess
from datetime import datetime

TOPE, NO_CORRI = 3, object()


def ruta(raiz, nombre, ext):
    base = os.path.join(raiz, ".consumidores")
    with contextlib.suppress(OSError):
        os.makedirs(base, exist_ok=True)
    return os.path.join(base, f"{nombre}.{ext}")


def _numero(path, subir=0, fijar=None):
    try:  # flock corto: contador atómico y portable, sin mtime
        with os.fdopen(os.open(path, os.O_RDWR | os.O_CREAT, 0o644), "r+") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            f.seek(0)
            try: n = int(f.read().strip() or 0)
            except ValueError: n = 0
            n = fijar if fijar is not None else n + subir
            f.seek(0); f.write(str(n)); f.truncate(); f.flush()
            return n
    except OSError:
        return 0


def _linea(log, texto):
    with contextlib.suppress(OSError):
        from lanzar import _recorta_tick_log
        with open(log, "a", encoding="utf-8") as f:
            f.write(f"{datetime.now().astimezone().isoformat(timespec='seconds')} {texto}\n")
        _recorta_tick_log(log)


def try_flock(path):
    """Flock NB: el archivo con el candado tomado, o None si está ocupado."""
    try: f = open(path, "a+")
    except OSError: return None
    try: fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError: f.close(); return None
    return f


@contextlib.contextmanager
def candado(raiz, nombre, *, ruta_candado=None, mensaje=None):
    """Flock NB del consumidor; rinde el pid o None si está tomado."""
    ruta_candado = ruta_candado or ruta(raiz, nombre, "lock")
    with contextlib.suppress(OSError):
        os.makedirs(os.path.dirname(ruta_candado), exist_ok=True)
    f = try_flock(ruta_candado)
    if f is None:
        dueno = 0
        with contextlib.suppress(OSError, ValueError):
            with open(ruta_candado) as ocupado:
                dueno = int(ocupado.read().strip() or 0)
        if mensaje: print(mensaje.format(pid=dueno))
        yield None; return
    with f:
        f.seek(0); f.write(f"{os.getpid()}\n"); f.truncate(); f.flush()
        try: yield os.getpid()
        finally: fcntl.flock(f, fcntl.LOCK_UN)


def asegurar(nombre, raiz, argv, *, log=None, env=None, popen=None, ruta_candado=None):
    """El evento: sube la generación y lanza solo si el candado está libre."""
    import gestion  # único guard para lanzar consumidores en el núcleo
    g = _numero(ruta(raiz, nombre, "gen"), 1)
    log = log or ruta(raiz, nombre, "log")
    if gestion.en_suite(): return
    if nombre != "despertar":  # DESPERTAR-PENDIENTE: el evento retoma, best-effort
        with contextlib.suppress(Exception, SystemExit):
            import despertar
            despertar.retomar_pendientes(despertar.raiz_buzon(raiz))
    with candado(raiz, nombre, ruta_candado=ruta_candado) as dueno:
        if dueno is None: _linea(log, f"ocupado g={g}"); return
    with contextlib.suppress(OSError):
        (popen or subprocess.Popen)(argv, stdin=subprocess.DEVNULL,
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                    start_new_session=True, env=env, cwd=raiz)  # CWD-NEUTRO: nunca el del llamador
        _linea(log, f"lanza g={g}")


def correr(nombre, raiz, trabajar, *, relanzar, tope=TOPE, ruta_candado=None,
           log=None, soltar=None, ocupado=None):
    """Trabaja bajo el flock, SUELTA y recién después relee la generación."""
    log = log or ruta(raiz, nombre, "log")
    if soltar is None:
        gestor = candado(raiz, nombre, ruta_candado=ruta_candado)
        if gestor.__enter__() is None:
            _linea(log, ocupado or f"ocupado g={_numero(ruta(raiz, nombre, 'gen'))}")
            return None
        soltar = lambda: gestor.__exit__(None, None, None)
    g0 = _numero(ruta(raiz, nombre, "gen")); _linea(log, f"tomó g={g0}")
    try: avance = trabajar()
    finally: soltar()
    if avance is NO_CORRI: return None
    g1 = _numero(ruta(raiz, nombre, "gen"))
    sin_path = ruta(raiz, nombre, "sin")
    sin = _numero(sin_path, 0, 0) if avance else _numero(sin_path, 1)
    if avance or g1 > g0:
        if avance or sin <= tope: _linea(log, f"relanza {g0}→{g1}"); relanzar()
        else: _linea(log, "tope")
    return avance
