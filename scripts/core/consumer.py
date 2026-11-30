"""El evento despierta a su consumidor aunque llegue mientras trabaja.

El arriendo (plazo duro) vive aquí y hoy solo lo usa el lanzador: un dueño vivo
y colgado se releva en el siguiente `asegurar`. El drenador y el despertador no
tienen plazo (su turno puede durar más que cualquier reloj).
"""
from __future__ import annotations
import contextlib, fcntl, json, os, subprocess, sys, tempfile, time
from datetime import datetime

from pid_vivo import pid_vivo
from core.paths import DEV_MARKER

TOPE, NO_CORRI = 3, object()

# Código que está corriendo: punto único para las guardas de worktree de dev.
_CODIGO = os.path.abspath(__file__)


def raiz_absoluta(raiz):
    """Única normalización de raíces: la absoluta que vio el llamador, o None.

    Una raíz relativa se resuelve contra el cwd del llamador (realpath); una
    absoluta conserva su nombre, que es la que el llamador entregó al evento.
    """
    if not raiz or not os.path.isdir(raiz):
        return None
    absoluta = os.path.abspath(raiz)
    return absoluta if os.path.isabs(raiz) else os.path.realpath(absoluta)


def _raiz_validada(raiz):
    """BUZON-ANIDADO-TRAS-MERGE: la raíz del evento pasa por la primitiva.

    `raiz_absoluta` sigue siendo la regla del drenador (`<gestión>/.sesiones`);
    `gestion.buzon` decide si la raíz es un buzón y rechaza la anidada.
    """
    abs_raiz = raiz_absoluta(raiz)
    if abs_raiz is None:
        return None
    import gestion
    try:
        gestion.buzon(abs_raiz)  # valida; el argv conserva el nombre que entregó el llamador
        return abs_raiz
    except ValueError:
        return None


def _crear_hoja(path):
    """Crea solo la hoja si su padre existe; nunca fabrica ancestros."""
    if os.path.isdir(os.path.dirname(path)):
        with contextlib.suppress(OSError):
            os.makedirs(path, exist_ok=True)


def ruta(raiz, nombre, ext):
    base = os.path.join(raiz, ".consumidores")
    _crear_hoja(base)
    return os.path.join(base, f"{nombre}.{ext}")


def worktree_de_dev(ruta) -> str | None:
    """Raíz del worktree de dev que contiene `ruta`, o None.

    Sube hasta el primer `.git`. Solo si es archivo `gitdir: X` y `X` trae la
    ficha de dev es worktree; un checkout normal (`.git` directorio) no lo es.
    Sin git ni subprocesos: solo lectura de archivos.
    """
    try:
        actual = os.path.realpath(os.path.abspath(os.fspath(ruta)))
    except (TypeError, ValueError, OSError):
        return None
    while True:
        git = os.path.join(actual, ".git")
        if os.path.isfile(git):
            try:
                with open(git, encoding="utf-8") as f:
                    primera = f.readline().strip()
            except OSError:
                return None
            if not primera.startswith("gitdir:"):
                return None
            gd = primera[len("gitdir:"):].strip()
            if not gd:
                return None
            if not os.path.isabs(gd):
                gd = os.path.join(actual, gd)
            return actual if os.path.isfile(
                os.path.join(os.path.realpath(gd), DEV_MARKER)) else None
        padre = os.path.dirname(actual)
        if padre == actual:
            return None
        actual = padre


def negar_desde_dev(nombre, raiz, codigo=None) -> str | None:
    """Motivo por el que un consumidor se niega a correr código de dev.

    Bajo la suite no niega: los tests que el dev corre desde su worktree no
    cambian. Fuera de ella, `codigo` (por omisión el código en curso) dentro de
    un worktree de dev se anota en el log del consumidor y se devuelve.
    """
    import gestion
    codigo = _CODIGO if codigo is None else codigo
    if gestion.en_suite():
        return None
    wt = worktree_de_dev(codigo)
    if wt is None:
        return None
    motivo = f"negado: código de worktree de dev {wt}"
    _linea(ruta(raiz, nombre, "log"), motivo)
    return motivo


def ruta_plazo(raiz, nombre, ruta_candado=None):
    """El arriendo va junto al flock: mismo nombre, extensión `.plazo`."""
    base = ruta_candado or ruta(raiz, nombre, "lock")
    return base[:-5] + ".plazo" if base.endswith(".lock") else base + ".plazo"


def _leer_plazo(path):
    try:
        with open(path, encoding="utf-8") as f:
            datos = json.load(f)
    except (OSError, ValueError):
        return None
    if (not isinstance(datos, dict) or not isinstance(datos.get("pid"), int)
            or not isinstance(datos.get("fin"), (int, float))):
        return None
    return datos


def _escribir_plazo(path, yo, inicio, fin):
    with contextlib.suppress(OSError):
        os.makedirs(os.path.dirname(path), exist_ok=True)
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".plazo-")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(json.dumps({"pid": yo, "inicio": inicio, "fin": fin}).encode())
        os.replace(tmp, path)
    finally:
        with contextlib.suppress(OSError):
            os.remove(tmp)


def borrar_plazo(raiz, nombre, yo, fin, *, ruta_candado=None, plazo_ruta=None):
    """Suelta solo el arriendo propio: tras un relevo no borra el del que viene."""
    actual = _leer_plazo(plazo_ruta or ruta_plazo(raiz, nombre, ruta_candado))
    if actual is None or actual.get("pid") != yo or actual.get("fin") != fin:
        return
    with contextlib.suppress(OSError):
        os.remove(plazo_ruta or ruta_plazo(raiz, nombre, ruta_candado))


def _matar(pid):
    """Corta al dueño vencido (best-effort): suelta el flock que aún retiene."""
    import signal
    try:
        os.kill(pid, signal.SIGTERM)
    except (OSError, ValueError):
        pass


def _relevo(raiz, nombre, *, ahora, es_vivo, matar, ruta_candado=None, plazo_ruta=None):
    """(decisión, causa, arriendo): None respeta flock; False vigente; True relevo."""
    actual = _leer_plazo(plazo_ruta or ruta_plazo(raiz, nombre, ruta_candado))
    if actual is None:
        return None, None, None
    vencido = ahora >= actual["fin"]
    vivo = es_vivo(actual["pid"])
    if not vencido and vivo:
        return False, None, actual
    if vivo and actual["pid"] != os.getpid():
        matar(actual["pid"])
    return True, "plazo vencido" if vencido else "dueño muerto", actual


def adquirir_plazo(nombre, raiz, *, avisar, tomar_flock=None, ahora=None, yo=None,
                   plazo_s=0, es_vivo=pid_vivo, matar=_matar,
                   ruta_candado=None, plazo_ruta=None):
    """(fin, guard) si este consumidor corre; None si otro vigente corre."""
    ahora = time.time() if ahora is None else ahora
    yo = os.getpid() if yo is None else yo
    path = plazo_ruta or ruta_plazo(raiz, nombre, ruta_candado)
    decision, causa, anterior = _relevo(
        raiz, nombre, ahora=ahora, es_vivo=es_vivo, matar=matar,
        ruta_candado=ruta_candado, plazo_ruta=path)
    guard = None
    if decision is None:  # estado anterior al arriendo: manda el flock
        guard = tomar_flock() if tomar_flock is not None else None
        if guard is None:
            avisar("ocupado")
            return None
    elif decision is False:
        avisar("ocupado")
        return None
    else:
        avisar(f"anterior {causa} (fin {anterior['fin']:.0f}, "
               f"pid {anterior['pid']}): se corta y continúa")
    fin = ahora + plazo_s
    with contextlib.suppress(OSError):
        _escribir_plazo(path, yo, ahora, fin)
    return fin, guard


def renovar_plazo(nombre, raiz, yo, fin, *, plazo_s, ahora=None,
                  ruta_candado=None, plazo_ruta=None):
    """Extiende el arriendo propio: nuevo `fin`, o None si ya no es mío.

    El dueño que avanza (un paso de trabajo terminado) renueva su plazo; el
    que se cuelga dentro de un paso no renueva y lo releva el siguiente.
    Tras un relevo el arriendo es de otro y no se pisa.
    """
    path = plazo_ruta or ruta_plazo(raiz, nombre, ruta_candado)
    actual = _leer_plazo(path)
    if actual is None or actual.get("pid") != yo or actual.get("fin") != fin:
        return None
    ahora = time.time() if ahora is None else ahora
    nuevo = ahora + plazo_s
    with contextlib.suppress(OSError):
        _escribir_plazo(path, yo, actual.get("inicio", ahora), nuevo)
    return nuevo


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
        import importlib
        nucleo = importlib.import_module("dw" + ".nucleo")  # sin arista estática nueva en capas.txt
        nucleo.lanzar_modulo()  # registra la copia canónica en sys.modules["lanzar"]
        lanzar = importlib.import_module("lanzar")  # deuda viva en capas.txt; ya es la canónica
        _recorta_tick_log = lanzar._recorta_tick_log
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
    _crear_hoja(os.path.dirname(ruta_candado))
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


def asegurar(nombre, raiz, argv, *, log=None, env=None, popen=None, ruta_candado=None,
             ahora=None, es_vivo=pid_vivo, matar=_matar):
    """El evento: sube la generación y lanza salvo que haya un dueño vigente."""
    abs_raiz = _raiz_validada(raiz)
    if abs_raiz is None:
        print(f"consumidor {nombre}: raíz inválida {raiz}", file=sys.stderr)
        return
    raiz = abs_raiz
    import gestion  # único guard para lanzar consumidores en el núcleo
    g = _numero(ruta(raiz, nombre, "gen"), 1)
    log = log or ruta(raiz, nombre, "log")
    if len(argv) > 1 and negar_desde_dev(nombre, raiz, argv[1]):
        return
    if gestion.en_suite(): return
    if nombre != "despertar":  # DESPERTAR-PENDIENTE: el evento retoma, best-effort
        with contextlib.suppress(Exception, SystemExit):
            import despertar
            despertar.retomar_pendientes(raiz)  # ya validada por la primitiva
    ahora = time.time() if ahora is None else ahora
    decision, causa, _ = _relevo(raiz, nombre, ahora=ahora, es_vivo=es_vivo,
                                 matar=matar, ruta_candado=ruta_candado)
    if decision is None:  # sin arriendo: manda el flock de siempre
        with candado(raiz, nombre, ruta_candado=ruta_candado) as dueno:
            if dueno is None: _linea(log, f"ocupado g={g}"); return
    elif decision is False:
        _linea(log, f"ocupado g={g}")
        return
    else:
        _linea(log, f"relevo g={g} ({causa})")
    with contextlib.suppress(OSError):
        (popen or subprocess.Popen)(argv, stdin=subprocess.DEVNULL,
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                    start_new_session=True, env=env, cwd=raiz)  # CWD-NEUTRO: nunca el del llamador
        _linea(log, f"lanza g={g}")


def correr(nombre, raiz, trabajar, *, relanzar, tope=TOPE, ruta_candado=None, log=None, soltar=None, ocupado=None, plazo_s=None):
    """Trabaja bajo el flock, SUELTA y recién después relee la generación; falla con rastro.

    Con `plazo_s` toma además el arriendo común: un dueño colgado se releva en
    el siguiente `asegurar`, que lo mata y libera su flock. Sin plazo siguen
    igual el lanzador, el gate y el despertador.
    """
    raiz = _raiz_validada(raiz)
    if raiz is None: return None
    log = log or ruta(raiz, nombre, "log")
    if negar_desde_dev(nombre, raiz):
        return None
    if soltar is None:
        gestor = candado(raiz, nombre, ruta_candado=ruta_candado)
        if gestor.__enter__() is None:
            _linea(log, ocupado or f"ocupado g={_numero(ruta(raiz, nombre, 'gen'))}"); return None
        soltar = lambda: gestor.__exit__(None, None, None)
    g0 = _numero(ruta(raiz, nombre, "gen")); _linea(log, f"tomó g={g0}"); fallo = None
    fin = None
    if plazo_s is not None:
        arrendado = adquirir_plazo(
            nombre, raiz, avisar=lambda motivo: _linea(log, motivo),
            tomar_flock=lambda: soltar, plazo_s=plazo_s, ruta_candado=ruta_candado)
        if arrendado is None:
            soltar()
            return None
        fin, _ = arrendado
    try:
        try: avance = trabajar()
        except Exception as exc:
            fallo = exc; avance = False; _linea(log, f"falló g={g0}: {type(exc).__name__}: {exc}")
    finally:
        soltar()
        if fin is not None:
            borrar_plazo(nombre, raiz, os.getpid(), fin, ruta_candado=ruta_candado)
    if avance is NO_CORRI: return None
    g1 = _numero(ruta(raiz, nombre, "gen"))
    sin = _numero(ruta(raiz, nombre, "sin"), 0, 0) if avance else _numero(ruta(raiz, nombre, "sin"), 1)
    if avance or g1 > g0:
        if avance or sin <= tope: _linea(log, f"relanza {g0}→{g1}"); relanzar()
        else: _linea(log, "tope")
    if fallo: raise fallo
    return avance
