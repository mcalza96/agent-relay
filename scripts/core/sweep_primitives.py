"""Low primitives of the background (RUST-50 bridge).

The notice line moved to `relay motor`: this module only marshals (reads
the gate rows, resolves paths) and delegates the formatting. Stateless
helpers without daemon decisions stay local. Same public API.
"""
from __future__ import annotations

import datetime
import json
import os
import sys
import tempfile
from pathlib import Path

import core.config as gestion
from core import paths as _paths
from core import rust_puente as _puente

VIGIA_NOMBRE = "vigia.jsonl"

# Hogar del reap: un solo diccionario compartido por watch, sweep y wake_loop.
CANDIDATAS_REAP: dict = {}


def iso_a_ms(iso) -> int | None:
    """ms de epoch desde un iso del puerto, o None sin reloj que medir."""
    if not iso or not isinstance(iso, str):
        return None
    try:
        return int(datetime.datetime.fromisoformat(
            iso[:-1] + "+00:00" if iso.endswith("Z") else iso).timestamp() * 1000)
    except ValueError:
        return None


def huerfano(pedido):
    """Datos del detectador y del `wt` temporal para un `interrumpido`."""
    base = tempfile.gettempdir()
    try:
        wts = [n for n in os.listdir(base) if n.startswith("gate-")
               and os.path.isdir(os.path.join(base, n, "wt"))
               and os.path.getmtime(os.path.join(base, n, "wt"))
               >= (pedido.get("inicio_ts") or 0)]
    except OSError:
        wts = []
    return {"detectado_por": "pid %d %s" % (os.getpid(), " ".join(sys.argv)),
            "wt_en_disco": wts}


def ruta_vigia(gestion: str) -> str:
    return os.path.join(gestion, ".sesiones", VIGIA_NOMBRE)


_TOPE_AVISO_PR = 300  # AVISOS-CORTOS: una línea, con la URL incluida


def _filas_gates(project: str) -> list[dict]:
    """Gate rows, newest last; a missing or broken book is no row."""
    try:
        ruta = Path(gestion.raiz_gestion(project), ".sesiones", "gates.jsonl")
        return [json.loads(linea) for linea in
                ruta.read_text(encoding="utf-8").splitlines() if linea.strip()]
    except (OSError, ValueError):
        return []


def _gate_resumen(project: str, pr: int, head: str) -> str:
    """`gate <resultado> <corridos>/<fallidos>/<errores>` de la fila del head.

    Sin fila legible, `gate sin fila`: el aviso nunca inventa un resultado.
    """
    nombre = os.path.basename(os.path.abspath(project))
    fila = next((f for f in reversed(_filas_gates(project))
                 if f.get("proyecto") == nombre and f.get("pr") == pr
                 and f.get("sha", f.get("head")) == head and isinstance(f.get("junit") or f.get("tests"), dict)), None)
    if fila is None:
        return "gate sin fila"
    t = fila.get("junit") or fila["tests"]  # el JUnit es el resultado único; `tests` es su conteo
    return (f"gate {fila.get('resultado') or '?'} "
            f"{t.get('tests', t.get('corridos', 0))}/{t.get('fallidos', 0)}/{t.get('errores', 0)}")


def linea_aviso_pr(entry: dict, data: dict, *, firmas: list[str], reporte: Path | None,
                   decisiones: str | None, atrasada: str | None, token: str, alcance: str,
                   mirar: str | None = None, root: str | None = None, margen: int = 0,
                   candados: str | None = None) -> str:
    """El cuerpo de la línea; el `[encargo]` lo pone quien llama (AST del gate).

    El formato y el recorte los decide `relay motor`; aquí solo se juntan
    las filas del libro, como antes.
    """
    return _puente.llamar("motor", {
        "op": "aviso.linea",
        "entrada": entry, "datos": data, "firmas": list(firmas),
        "reporte": reporte, "decisiones": decisiones, "atrasada": atrasada,
        "token": token, "alcance": alcance, "mirar": mirar, "root": root,
        "barrido": str(_paths.ruta_nueva("barrido")),
        "filas": _filas_gates(entry.get("project") or ""),
        "margen": margen, "candados": candados,
    })["texto"]
