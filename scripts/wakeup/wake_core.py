"""Wake nucleus bridge (RUST-54): the decision lives in `relay motor`.

Same public surface as the retired nucleus; every decision (`ronda`,
log reads, anchor state) runs in the binary via `despertar.*` ops
(`crates/relay-engine/src/despertar*.rs`). Here only evidence is gathered
(the unread callbacks, the notice builder) and effects run (delivering,
recording). No eligibility logic: the loop below only executes what the
`despertar.ronda` directive says.
"""
from __future__ import annotations

import contextlib
import datetime
import fcntl
import os
import re

from core import rust_puente as _puente

FORMATO = "%Y-%m-%d %H:%M %z"

AGRUPABLES = frozenset({"aviso", "oportunidades"})
_ETIQUETA = re.compile(r"^\[([^\]]+)\]")

TOPE_RONDAS = 100


def _ahora_y_desplazamiento():
    ahora = datetime.datetime.now().astimezone()
    return ahora.timestamp(), int(utcoffset_total(ahora))


def utcoffset_total(ahora) -> int:
    delta = ahora.utcoffset()
    return int(delta.total_seconds()) if delta is not None else 0


def ruta_log(root: str) -> str:
    return os.path.join(root, ".wakes.log")


def registrar(root: str, pm: str, what: str) -> None:
    ahora, desplazamiento = _ahora_y_desplazamiento()
    _puente.llamar("motor", {"op": "despertar.registrar", "root": root,
                             "pm": pm, "que": what, "ahora": ahora,
                             "desplazamiento": desplazamiento})


def ids_anunciados(root: str, pm: str, sid: str) -> set[str]:
    return set(_puente.llamar("motor", {"op": "despertar.anunciados",
                                       "root": root, "pm": pm,
                                       "sid": sid})["ids"])


def no_despertable_anunciado(root: str, pm: str, sid: str) -> bool:
    return bool(_puente.llamar("motor", {"op": "despertar.anunciados",
                                        "root": root, "pm": pm,
                                        "sid": sid})["no_despertable"])


def etiqueta_de(texto: str) -> str:
    m = _ETIQUETA.match(texto or "")
    return m.group(1).lower() if m else ""


def ultimo_despertar(root: str, pm: str) -> float | None:
    return _puente.llamar("motor", {"op": "despertar.ultimo",
                                    "root": root, "pm": pm})["ts"]


def es_agrupable(mensaje) -> bool:
    return etiqueta_de(getattr(mensaje, "text", "") or "") in AGRUPABLES


@contextlib.contextmanager
def candado_buzon(root: str, pm: str):
    """One waker per mailbox at a time. Yields False when another holds it."""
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
                    despertable=None, ventana_s: float = 0) -> str:
    """Wakes the mailbox session while new unread ids arrive; returns the line.

    Each round lists the unread, asks the binary (`despertar.ronda`) and
    executes its directive; callbacks stay for evidence (listing, building)
    and effects (delivering, recording), never for decisions.
    """
    rondas = 0
    while True:
        msgs = no_leidos()
        if not msgs:
            return "nothing new unread"
        try:
            if observar_ronda is not None:
                observar_ronda(msgs)
        except Exception:
            pass  # an auxiliary alarm never blocks the wake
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
        respuesta = _puente.llamar("motor", {
            "op": "despertar.ronda", "root": root, "pm": pm, "sid": sid,
            "mensajes": [{"id": m.id, "texto": getattr(m, "text", "") or ""}
                         for m in msgs],
            "anunciados": sorted(anunciados(sid)),
            "despertable": True if despertable is None else bool(despertable(sid)),
            "ocupada": bool(ocupada(sid)),
            "ventana_s": ventana_s, "ahora": datetime.datetime.now().astimezone().timestamp()})
        directiva, nuevos = respuesta["directiva"], respuesta.get("nuevos", [])
        if directiva == "NadaNuevo":
            return "nothing new unread"
        if directiva == "SinSesion":  # decided without a session (kept for parity)
            try:
                if avisar_sin_sesion is not None:
                    avisar_sin_sesion(msgs)
            except Exception:
                pass
            what = mensaje_sin_sesion()
            registrar_decision(what)
            return what
        if directiva == "NoDespertable":
            what = f"skipped: {sid} no despertable por CLI (sesión interactiva)"
            registrar_decision(what)
            return what
        if directiva == "NoDespertableYa":
            # Already on the log: report it, never record it twice.
            return f"skipped: {sid} no despertable por CLI (sesión interactiva)"
        if directiva == "Agrupado":
            what = f"agrupado: {sid} espera {' '.join(nuevos)}"
            registrar_decision(what)
            return what
        if directiva == "Ocupada":
            what = f"busy: {sid}"
            registrar_decision(what)
            return what
        ids = [m.id for m in no_leidos()]
        aviso = construir_aviso(ids)
        cargados = getattr(aviso, "ids", None) or ids
        what = f"woke {sid} for {' '.join(cargados)}"
        if not ids:
            return what
        if not entregar(sid, aviso):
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
