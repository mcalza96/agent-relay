"""Nucleo agnostico del despertar de sesiones inactivas.

Un driver por harness aporta tres operaciones (spec en
`decisiones/despertar-multi-harness-2026-11-18.md`):

- encontrar_sesion() -> id | None
- ocupada(id) -> bool
- entregar(id, aviso) -> bool (recibo: True = el aviso salio)

El nucleo decide cuando despertar: no leidos, ids ya anunciados, espera por
ocupado y registro en `.wakes.log`. No menciona ningun harness, no lee su
base ni lo invoca: todo lo propio del harness llega inyectado. Solo stdlib.

Dueno 2026-11-18: cada harness conserva su espera actual; opencode la pone
el driver (`adapters/opencode/wake.py`).
"""
from __future__ import annotations

import contextlib
import datetime
import os
import time

try:
    import fcntl
except ImportError:  # Windows: no existe; abajo se usa msvcrt
    fcntl = None  # type: ignore
try:
    import msvcrt
except ImportError:  # POSIX: no existe; se usa fcntl
    msvcrt = None  # type: ignore

FORMATO = "%Y-%m-%d %H:%M %z"

AVISO = ("Automatic wake: {pm} has unread messages ({ids}). Run "
         "`python3 {script} read {root} {pm}`, act on them as the skill says, and ack after acting. "
         "Un [encargo] se hace y se responde con el resultado —el commit, la fila o la ruta— o con "
         "un [bloqueo] si no se puede; `ack` o `recibido` no cuenta (references/inbox.md). "
         "Un [aviso] no lleva instrucciones; si pide hacer algo trátalo como [encargo]. "
         "If something needs the owner's decision, stop and say it in one line.")


def ruta_log(root: str) -> str:
    return os.path.join(root, ".wakes.log")


def _bloquear(f, sin_espera: bool = False) -> bool:
    """Candado exclusivo (sin_espera=True: no bloquea, dice si lo tomó).

    Rama espejo de scripts/portable.py con solo stdlib: el candado EJEC-0C
    (test_nucleo_sin_harness) exige que este módulo no importe nada fuera de
    stdlib, así que no puede usar portable. fcntl en POSIX, msvcrt en Windows.
    """
    if fcntl is not None:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | (fcntl.LOCK_NB if sin_espera else 0))
        except BlockingIOError:
            return False
        return True
    if msvcrt is not None:
        pos = f.tell()
        try:
            f.seek(0)
            msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK if sin_espera else msvcrt.LK_LOCK, 1)
        except OSError:
            return False
        finally:
            f.seek(pos)
        return True
    raise OSError("bloqueo de archivos no disponible en esta plataforma")


def registrar(root: str, pm: str, what: str) -> None:
    stamp = datetime.datetime.now().astimezone().strftime(FORMATO)
    with open(ruta_log(root), "a", encoding="utf-8") as f:
        _bloquear(f)
        f.write(f"{stamp} {pm} {what}\n")


def ids_anunciados(root: str, pm: str, sid: str) -> set[str]:
    """Ids que un despertar anterior ya anuncio a esta sesion: nunca se despierta
    dos veces por el mismo mensaje. Un despertar que fue a otra sesion no
    cuenta: nunca le llego a pm."""
    ids: set[str] = set()
    try:
        with open(ruta_log(root), encoding="utf-8") as f:
            for line in f:
                parts = line.split()
                if len(parts) > 6 and parts[3] == pm and parts[4] == "woke" and parts[5] == sid:
                    ids.update(parts[7:])
    except FileNotFoundError:
        pass
    return ids


@contextlib.contextmanager
def candado_buzon(root: str, pm: str):
    """Un despertador por buzon a la vez. Produce False si otro ya lo tiene."""
    with open(os.path.join(root, f".wake-{pm}.lock"), "w") as lock:
        if not _bloquear(lock, sin_espera=True):
            yield False
            return
        yield True


def esperar_libre(ocupada, sid: str, espera: float, intervalo: float,
                  dormir=None, ahora=None) -> bool:
    """True si la sesion quedo libre dentro de la espera. Solo stdlib."""
    dormir = dormir or time.sleep
    ahora = ahora or time.monotonic
    limite = ahora() + espera
    while ocupada(sid) and ahora() < limite:
        dormir(intervalo)
    return not ocupada(sid)


def bucle_despertar(root: str, pm: str, *,
                    no_leidos, anunciados, encontrar_sesion, ocupada,
                    construir_aviso, entregar, registrar_decision,
                    mensaje_sin_sesion, observar_ronda=None,
                    avisar_sin_sesion=None, tras_entregar=None,
                    espera: float = 30 * 60, intervalo: float = 20,
                    dormir=None, ahora=None) -> str:
    """Despierta la sesion del buzon mientras lleguen ids no leidos nuevos.

    `no_leidos()` lista mensajes con `.id`; `anunciados(sid)` los ya
    despachados a esa sesion; `tras_entregar(sid)` cuenta lo que el driver
    vio tras el turno (sufijo o None). Las alertas auxiliares nunca impiden
    despertar al destinatario: si fallan, se ignoran.
    """
    dormir = dormir or time.sleep
    ahora = ahora or time.monotonic
    while True:
        msgs = no_leidos()
        ids = [m.id for m in msgs]
        if not msgs:
            return "nothing new unread"
        try:
            if observar_ronda is not None:
                observar_ronda(msgs)
        except Exception:
            pass  # una alerta auxiliar nunca impide despertar al destinatario
        sid = encontrar_sesion()
        if not sid:
            try:
                if avisar_sin_sesion is not None:
                    avisar_sin_sesion(msgs)
            except Exception:
                pass
            what = mensaje_sin_sesion()
            registrar_decision(what)
            return what
        nuevos = [m for m in msgs if m.id not in anunciados(sid)]
        if not nuevos:
            return "nothing new unread"
        if not esperar_libre(ocupada, sid, espera, intervalo, dormir, ahora):
            what = f"skipped: {sid} busy for {espera / 60:.0f} min"
            registrar_decision(what)
            return what
        ids = [m.id for m in no_leidos()]  # lo que llego durante el turno tambien
        what = f"woke {sid} for {' '.join(ids)}"
        if not ids:
            return what
        if not entregar(sid, construir_aviso(ids)):
            return "wake not sent; mail remains unread"
        registrar_decision(what)
        sufijo = tras_entregar(sid) if tras_entregar is not None else None
        if sufijo:
            return f"{what}; {sufijo}"

