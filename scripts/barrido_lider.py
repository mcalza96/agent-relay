"""Líder único del barrido por buzón (LANZAR-LIDER).

Cada instancia del plugin (una por sesión) corría su propio `lanzar.py` y su
propio `despertar --reap` cada 60 s (medido 2026-11-20: 40 reaps descartados
y 1641 ticks omitidos por minuto en agent-relay, más 6 + 204 en costos).
Ahora una sola instancia —el líder— corre el barrido; las demás no lanzan
procesos.

Mecanismo: candado de máquina con latido (lease), uno por buzón. El archivo
va directo en el temporal del sistema (sin subdirectorio, sin crear nada:
ningún mkdir; tmpdir siempre existe) y se nombra con el sha1 del buzón real:
buzones distintos (proyectos distintos)
barren cada uno con su líder sin bloquearse entre sí. Gana quien lo crea (link atómico) o
quien toma el resto con rename atómico; nunca se borra antes de reclamar
(borrar duplicaba líderes). El líder refresca el latido en cada tick (TTL 150 s = 2,5
ticks: un tick lento no pierde el liderazgo). Si el líder muere, su latido
se vence (o su pid deja de existir) y otra instancia lo toma en el próximo
tick: el relevo es automático, sin dejar el barrido muerto.

Doble cara del mismo protocolo (ver `adapters/opencode/inbox.js`, que lo
reimplementa en Node para decidir SIN lanzar procesos: lee el JSON y prueba
el pid con kill 0): `lanzar.py` y `wake.py --reap` lo revalidan en Python por
si alguien los invoca a mano. Si dos líderes coexisten un instante (carrera
en el relevo), los candados ya existentes (tick.lock, reap.lock) serializan
el trabajo: el segundo sale con 0 como antes.

Si el directorio no se puede usar, se asume liderazgo (la disponibilidad
manda sobre la exclusión, igual que `_reap_try_lock`): vuelve el
comportamiento anterior, nunca un barrido roto.
"""
from __future__ import annotations

import hashlib
import os
import tempfile
import time
from pid_vivo import pid_vivo

TTL_S = 150  # 2,5 ticks de 60 s: un tick lento no pierde el liderazgo
DIR_ENV = "AGENT_RELAY_BARRIDO_DIR"  # solo tests: directorio que crea el test
LIDER_ENV = "AGENT_RELAY_LIDER_PID"
PREFIJO = "agent-relay-barrido-lider"
FONDO_LATIDO = "agent-relay-fondo.json"  # un solo job por máquina: latido fijo


def ruta(buzon: str) -> str:
    # Opción c: latido directo en el temporal del sistema, sin subdirectorio
    # y sin crear nada (mkdir en plugins tripea test_buzon_huerfano).
    real = os.path.realpath(os.path.abspath(buzon))
    sello = hashlib.sha1(real.encode()).hexdigest()[:16]
    base = os.environ.get(DIR_ENV) or tempfile.gettempdir()
    return os.path.join(base, f"{PREFIJO}-{sello}.json")


def leer(path: str) -> dict | None:
    """El latido actual, o None si no hay líder (falta o corrupto)."""
    try:
        with open(path, encoding="utf-8") as f:
            import json
            actual = json.load(f)
    except (OSError, ValueError):
        return None
    if (not isinstance(actual, dict) or not isinstance(actual.get("pid"), int)
            or not isinstance(actual.get("ts"), (int, float))):
        return None
    return actual


def _datos(yo: int, buzon: str, ahora: float) -> bytes:
    import json
    return json.dumps({"pid": yo, "proyecto": os.path.realpath(os.path.abspath(buzon)),
                       "ts": ahora}).encode()


def _volcar_atomico(path: str, datos: bytes, reemplazo: bool) -> bool:
    """Escribe `datos` sin lecturas parciales: tmp + link (reclamo: falla si ya
    existe) o tmp + replace (refresco del dueño). Quien lee ve el latido viejo
    o el nuevo, nunca un JSON a medias (eso duplicaba líderes con 27
    contendientes)."""
    import tempfile
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path) or ".", prefix=".latido-")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(datos)
        if reemplazo:
            os.replace(tmp, path)
            return True
        try:
            os.link(tmp, path)
            return True
        except FileExistsError:
            return False
    finally:
        try:
            os.remove(tmp)
        except OSError:
            pass


def _escribir(path: str, yo: int, buzon: str, ahora: float) -> None:
    _volcar_atomico(path, _datos(yo, buzon, ahora), reemplazo=True)


def _relevar(path: str, yo: int, buzon: str, ahora: float, es_vivo) -> bool:
    """Relevo atómico cuando no hay líder vigente (falta, corrupto, vencido o
    dueño muerto): solo uno se queda con el archivo.

    Nunca se borra antes de reclamar (eso duplicaba líderes: un contendiente
    borraba el reclamo fresco de otro). Primero intento directo por link; si
    hay algo vigente, se revalida; si no, se toma con rename (atómico: solo
    uno lo logra) y se reclama sobre el nombre libre. Como resguardo quedan
    los candados ya existentes (tick.lock, reap.lock).
    """
    datos = _datos(yo, buzon, ahora)
    try:
        if _volcar_atomico(path, datos, reemplazo=False):
            return True  # nadie reclamaba: el link decidió
    except OSError:
        return True  # sin candado usable: disponibilidad manda
    actual = leer(path)
    if actual is not None:
        if actual["pid"] == yo:
            try:
                _escribir(path, yo, buzon, ahora)
            except OSError:
                pass
            return True
        try:
            fresco = (ahora - float(actual["ts"])) < TTL_S
        except (TypeError, ValueError):
            fresco = False
        if fresco and es_vivo(actual["pid"]):
            return False  # otro reclamó entre medio y está vigente
    respaldo = f"{path}.relevo-{yo}-{time.monotonic_ns()}"
    try:
        os.rename(path, respaldo)  # toma atómica del resto: solo uno gana
    except OSError:
        return False
    try:
        try:
            return _volcar_atomico(path, datos, reemplazo=False)
        except OSError:
            return True  # sin candado usable: disponibilidad manda
    finally:
        try:
            os.remove(respaldo)
        except OSError:
            pass


def _nucleo(path: str, yo: int, buzon: str, ahora: float, es_vivo) -> bool:
    """El protocolo sobre un latido ya resuelto (reclamo, relevo, refresco)."""
    actual = leer(path)
    if actual is not None:
        if actual["pid"] == yo:
            try:
                _escribir(path, yo, buzon, ahora)
            except OSError:
                pass
            return True
        lider = os.environ.get(LIDER_ENV)
        if lider and lider.isdecimal() and int(lider) == actual["pid"] and es_vivo(actual["pid"]):
            return True  # descendiente del líder: trabaja en su nombre
        try:
            fresco = (ahora - float(actual["ts"])) < TTL_S
        except (TypeError, ValueError):
            fresco = False
        if fresco and es_vivo(actual["pid"]):
            return False  # hay líder vivo: no se lanzan procesos
    # Falta, corrupto, vencido o dueño muerto: relevo atómico (solo uno gana).
    return _relevar(path, yo, buzon, ahora, es_vivo)


def soy_lider(buzon: str, *, yo: int | None = None,
              ahora: float | None = None, es_vivo=pid_vivo) -> bool:
    """True si esta instancia corre el barrido de `buzon` (y refresca su latido).

    El líder suele ser el plugin (inbox.js), que guarda SU pid y lanza
    `lanzar.py` / `wake.py --reap` y sus descendientes heredan
    AGENT_RELAY_LIDER_PID del plugin: trabajan en su nombre sin tocar el latido.

    `yo`/`ahora`/`es_vivo` solo existen para los tests (pids y reloj simulados).
    """
    yo = os.getpid() if yo is None else yo
    ahora = time.time() if ahora is None else ahora
    try:
        path = ruta(buzon)
    except OSError:
        return True  # sin candado usable: disponibilidad manda
    return _nucleo(path, yo, buzon, ahora, es_vivo)


def ruta_fondo() -> str:
    """Latido del job único por máquina (FONDO-UNICO): nombre fijo, no por buzón."""
    base = os.environ.get(DIR_ENV) or tempfile.gettempdir()
    return os.path.join(base, FONDO_LATIDO)


def soy_lider_fondo(*, yo: int | None = None,
                    ahora: float | None = None, es_vivo=pid_vivo) -> bool:
    """True si esta instancia corre la vuelta del fondo único.

    Mismo protocolo que `soy_lider` sobre el latido fijo de la máquina: si
    dos jobs de fondo quedaron cargados (el único + un legacy por proyecto),
    el segundo sale sin barrer dos veces.
    """
    yo = os.getpid() if yo is None else yo
    ahora = time.time() if ahora is None else ahora
    try:
        path = ruta_fondo()
    except OSError:
        return True  # sin candado usable: disponibilidad manda
    return _nucleo(path, yo, "fondo", ahora, es_vivo)
