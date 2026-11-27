"""Nucleo agnostico del despertar de sesiones inactivas.

Un driver por harness aporta tres operaciones (spec en
`decisiones/despertar-multi-harness-2026-11-18.md`):

- encontrar_sesion() -> id | None
- ocupada(id) -> bool
- entregar(id, aviso) -> bool (recibo: True = el aviso salio)

El nucleo decide cuando despertar: no leidos, ids ya anunciados, aviso
inmediato ante ocupada (`busy`, sin esperar) y registro en `.wakes.log`.
No menciona ningun harness, no lee su
base ni lo invoca: todo lo propio del harness llega inyectado. Solo stdlib.

Dueno 2026-11-18: cada harness conservaba su espera actual; dueno 2026-11-24:
ya no hay espera en ningun harness (DESPERTAR-SIN-ESPERA rework3 la borro).
Dueno 2026-11-24 (DESPERTAR-SIN-ESPERA): con la sesion ocupada no se espera:
se registra `busy: <sid>` y se termina; el reintento lo hace la siguiente
pasada del barrido o la proxima escritura del buzon.
"""
from __future__ import annotations

import contextlib
import datetime
import fcntl
import os

FORMATO = "%Y-%m-%d %H:%M %z"

# Tope anti-cuelgue del bucle (DESPERTAR-SIN-ESPERA rework M-85): si los
# dobles o el log no avanzan, el bucle entregaria en infinito con memoria y
# log creciendo sin cota. No es un umbral tunable (no va a umbrales.py):
# 100 rondas esta muy por encima de cualquier turno sano (1-3) y muy por
# debajo de un cuelgue (millones).
TOPE_RONDAS = 100

AVISO = ("Automatic wake: {pm} has unread messages ({ids}). Run "
         "`python3 {script} read {root} {pm}`, act on them as the skill says, and ack after acting. "
         "Un [encargo] se hace y se responde con el resultado —el commit, la fila o la ruta— o con "
         "un [bloqueo] si no se puede; `ack` o `recibido` no cuenta (references/inbox.md). "
         "Un [aviso] no lleva instrucciones; si pide hacer algo trátalo como [encargo]. "
         "If something needs the owner's decision, stop and say it in one line.")


def ruta_log(root: str) -> str:
    return os.path.join(root, ".wakes.log")


def registrar(root: str, pm: str, what: str) -> None:
    stamp = datetime.datetime.now().astimezone().strftime(FORMATO)
    with open(ruta_log(root), "a", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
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


def no_despertable_anunciado(root: str, pm: str, sid: str) -> bool:
    """La marca `skipped: <sid> no despertable` ya está en el log de ese buzón.

    Mismo patrón que `ids_anunciados`: solo el log, sin archivo de estado nuevo
    y sin volver a leer el transcript del harness.
    """
    try:
        with open(ruta_log(root), encoding="utf-8") as f:
            for line in f:
                parts = line.split()
                if (len(parts) > 6 and parts[3] == pm and parts[4] == "skipped:"
                        and parts[5] == sid and parts[6] == "no"):
                    return True
    except FileNotFoundError:
        pass
    return False


@contextlib.contextmanager
def candado_buzon(root: str, pm: str):
    """Un despertador por buzon a la vez. Produce False si otro ya lo tiene."""
    with open(os.path.join(root, f".wake-{pm}.lock"), "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield False
            return
        yield True


def bucle_despertar(root: str, pm: str, *,
                    no_leidos, anunciados, encontrar_sesion, ocupada,
                    construir_aviso, entregar, registrar_decision,
                    mensaje_sin_sesion, observar_ronda=None,
                    avisar_sin_sesion=None, tras_entregar=None,
                    despertable=None) -> str:
    """Despierta la sesion del buzon mientras lleguen ids no leidos nuevos.

    `no_leidos()` lista mensajes con `.id`; `anunciados(sid)` los ya
    despachados a esa sesion; `tras_entregar(sid)` cuenta lo que el driver
    vio tras el turno (sufijo o None). Las alertas auxiliares nunca impiden
    despertar al destinatario: si fallan, se ignoran.

    Con la sesion ocupada no se espera: se registra `busy: <sid>` y se
    termina de inmediato, sin dormir y sin entregar nada
    (DESPERTAR-SIN-ESPERA, dueno 2026-11-24). El reintento queda en la
    proxima pasada del barrido o del watcher, que vuelve a llamar con los
    mismos no-leidos intactos.

    Tope anti-cuelgue (M-85): cada entrega que no deja nada nuevo por
    anunciar suma una ronda; al llegar a `TOPE_RONDAS` se registra y se
    devuelve un `error:` explicito en vez de entregar en infinito. Un turno
    sano usa 1-3 rondas; el tope solo salta si `anunciados` no avanza.
    """
    rondas = 0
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
        if despertable is not None:
            what = f"skipped: {sid} no despertable por CLI (sesión interactiva)"
            if no_despertable_anunciado(root, pm, sid):
                return what  # ya decidido: ni registra ni lee el transcript
            if not despertable(sid):
                registrar_decision(what)
                return what
        nuevos = [m for m in msgs if m.id not in anunciados(sid)]
        if not nuevos:
            return "nothing new unread"
        if ocupada(sid):
            what = f"busy: {sid}"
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
        rondas += 1
        if rondas >= TOPE_RONDAS:
            what = (f"error: tope de rondas ({TOPE_RONDAS}): {sid} recibe "
                    "pero anunciados no avanza")
            registrar_decision(what)
            return what

