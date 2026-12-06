"""MOTOR-RESUME: un pedido lanzado sin commit y sin dev declara qué espera.

Puente (RUST-65): la decisión vive en `relay motor` (op `reaccion.resume`,
`crates/relay-engine/src/reacciones.rs`). Aquí solo se juntan las evidencias
(sesión viva, inicio, hora, tope de `umbrales`) y se ejecutan los efectos: la
espera en el recibo y el aviso al PM con sus dos salidas.
"""
from __future__ import annotations

import time

import core.pid as _pid
import core.rust_puente as _puente
import messaging.routing as ruteo
import core.thresholds as umbrales
from core import turn
from core.records import epoch
from messaging.store import proyectar_recibo

ORDEN = 30
REGLA = "resume"


def _decision(entry: dict, data: dict) -> dict:
    """Efecto que decide el binario; sin `lanzado` ni espera propia no se le llama."""
    if data.get("status") != "lanzado" and (data.get("espera") or {}).get("regla") != REGLA:
        return {"efecto": None}
    proyecto = entry.get("project") or data.get("project")
    tope = float(umbrales.leer(proyecto).get(
        "detenido_min", umbrales.POR_DEFECTO["detenido_min"]))
    claves = ("status", "commit", "resume_enviado", "espera")
    return _puente.llamar("motor", {
        "op": "reaccion.resume", "datos": {k: data.get(k) for k in claves},
        "de": entry.get("de", entry.get("dependencias_abiertas")),
        "vivo": _pid.pid_vivo(data.get("session")),
        "inicio": epoch(data.get("created") or data.get("lanzado_ts")
                        or entry.get("ts") or data.get("ts")),
        "ahora": time.time(), "tope_s": tope * umbrales.SEG_POR_MIN})


def _salidas(root: str, entry: dict, pid: str, ticket: str, motivo: str) -> str:
    """Las dos salidas que el PM decide, citadas con el mismo formato del motor."""
    relanzar = turn.cita("inbox", "lanzar", root, "--pm", str(entry.get("pm") or ""),
                         "--ticket", ticket, "--retry")
    descartar = turn.cita("dev_worktree", "descartar", root, "--pedido", pid,
                          "--motivo", motivo)
    return f"relanza con {relanzar} o descarta con {descartar}"


def aplica(root: str, entry: dict, data: dict) -> bool:
    entry["_resume"] = _decision(entry, data)
    return entry["_resume"]["efecto"] is not None


def avanzar(root: str, entry: dict, data: dict) -> None:
    efecto = entry.pop("_resume", None) or _decision(entry, data)
    pid = data["id"]
    ticket = entry.get("ticket") or data.get("ticket") or pid
    pm = entry.get("pm") or data.get("pm")
    de = efecto["de"]

    if efecto["efecto"] == "retomar":
        proyectar_recibo(root, pid, None, _quitar=("espera",), resume_enviado=de)
        data.pop("espera", None)
        data["resume_enviado"] = de
        texto = (f"[encargo] {ticket}: {pid} esperaba {de} (cerrado); "
                 f"{_salidas(root, entry, pid, ticket, f'dependencia {de} resuelta')}")
        ruteo.enviar(root, "tecnico", REGLA, texto, pm=pm, ticket=ticket,
                     hecho="resume:retomar", objeto=pid, head=de)
        return

    tipo = efecto["tipo"]
    proyectar_recibo(root, pid, None, espera={"regla": REGLA, "tipo": tipo, "de": de,
                                          "desde": time.time(), "commit": None})
    if tipo == "sin-causa":
        motivo = "pedido detenido sin commit ni dependencia abierta"
        texto = (f"[encargo] {ticket}: {pid} {motivo}; "
                 f"{_salidas(root, entry, pid, ticket, motivo)}")
        ruteo.enviar(root, "tecnico", REGLA, texto, pm=pm, ticket=ticket,
                     hecho="resume:sin-causa", objeto=pid, head=ticket)
