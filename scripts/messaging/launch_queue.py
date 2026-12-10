"""ESTRUCTURA-CORTE-INBOX: cola de lanzamiento, recibos y pedido abierto."""
from __future__ import annotations

import datetime
import json
import os
import re

from core import rust_puente
from core.paths import queue_dir  # COLA-RUTA-EN-CORE
from core.records import recibos as leer_recibos  # CORTE-CAPAS-MAILBOX

FMT = "%Y-%m-%d %H:%M %z"  # RUST-93B2-HUBS: formato Unico, antes en messaging.store

try:
    import core.config as gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore


# Store reads live in the row's own driver (canonical in
# relay-harness/src/sesion.rs). The route and the harness name come from
# the port as data, so governed code spells neither paths nor harnesses.


def _driver():
    import harness as puerto
    return puerto.driver_wake(puerto.propio())


def sesiones_puerto(root: str) -> list[dict]:
    try:
        sesiones = getattr(_driver(), "_store_sesiones", None)
        if not callable(sesiones):
            return []
        filas = sesiones()
        return [f for f in filas if isinstance(f, dict) and f.get("id")]
    except Exception:
        return []


def turno_puerto(root: str, sid: str) -> dict:
    return {}


def contexto_reclamo_puerto(root: str, sid: str) -> dict | None:
    return None


def estado_puerto(root: str, sid: str) -> str | None:
    try:
        estado = getattr(_driver(), "_store_sesion_estado", None)
        if not callable(estado):
            return None
        return estado(sid)
    except Exception:
        return None


def ms_de(valor) -> float | None:
    """Cuando del puerto (ISO o ms) a ms desde época; None si no se lee."""
    if isinstance(valor, (int, float)) and not isinstance(valor, bool):
        return float(valor)
    if not isinstance(valor, str) or not valor:
        return None
    try:
        return datetime.datetime.fromisoformat(valor.replace("Z", "+00:00")).timestamp() * 1000
    except ValueError:
        return None


def pending(root: str, buzon: str | None = None, sesion: str | None = None) -> str:
    """Línea del hook (implementación en `despertar.py`, su núcleo)."""
    import wakeup.wake as despertar  # diferido: despertar importa inbox
    return despertar.texto_pending(root, buzon, sesion)


def age_hours(sent: str, today: datetime.datetime) -> float | None:
    try:
        return (today - datetime.datetime.strptime(sent, FMT)).total_seconds() / 3600
    except ValueError:
        return None


def write_request(path: str, data: dict) -> None:
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump({k: v for k, v in data.items() if not k.startswith("_")}, f, ensure_ascii=False)
    os.replace(tmp, path)


def devs_procesados(root: str) -> set[str]:
    """Devs que reap_finished ya procesó (el `.aviso-dev` de la cola): el registro que evita avisar
    dos veces y el único que autoriza borrar su sesión, así que también dice que ya no corren."""
    try:
        with open(os.path.join(queue_dir(root), ".aviso-dev"), encoding="utf-8") as f:
            return {line.strip() for line in f if line.strip()}
    except FileNotFoundError:
        return set()


def status_recibo(root: str, pedido_id: str) -> str | None:
    """`status` del recibo; None sin recibo legible (lector único)."""
    return next((d.get("status") for pid, d, _ in leer_recibos(root) if pid == pedido_id), None)


def read_dev_prompt(path: str, ticket: str) -> str:
    """El prompt del dev; si no abre con `TO:`, se lo pone el lanzador desde el ticket
    (`TO: dev-<ticket>`, la convención de los prompts reales) en vez de rechazarlo."""
    with open(path, encoding="utf-8-sig") as file:
        text = file.read()
    if re.fullmatch(r"TO:[ \t]+\S.*", text.partition("\n")[0]):
        return text
    return f"TO: dev-{ticket}\n\n{text}"


def _linea_limpia(root: str, linea: str) -> None:
    """LINEA-CIERRE-LIMPIO punto 4 (RUST-66 3e: relay-request::lineas_limpia): la línea
    declarada no arrastra commits de tickets dropped/closed fuera de main."""
    respuesta = rust_puente.llamar("request line", {"op": "line.exigir_limpia", "root": str(root), "nombre": linea})
    if "error" in respuesta:
        raise ValueError(respuesta["error"])
