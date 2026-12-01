"""Primitivas bajas del fondo (ESTRUCTURA-CORTE-CAPAS-FONDO R3).

Antes vivían en `sweep/` y las subían a buscar capas 2 y 1. Son lecturas y
formatos sin estado de capa alta: su casa es la capa 0. Las acciones de capa
alta (`avisar`, `sincronizar`, `muestrear`, …) NO viven aquí ni en un registro
global: las llama su capa directamente y la arista, si queda, se declara en
`capas.txt`. Aquí solo hay dato sin estado: `iso_a_ms`, `CANDIDATAS_REAP`,
`huerfano`, `ruta_vigia`, `_gate_resumen` y `linea_aviso_pr`.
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


def _gate_resumen(project: str, pr: int, head: str) -> str:
    """`gate <resultado> <corridos>/<fallidos>/<errores>` de la fila del head.

    Sin fila legible, `gate sin fila`: el aviso nunca inventa un resultado.
    """
    ruta = Path(gestion.raiz_gestion(project), ".sesiones", "gates.jsonl")
    try:
        filas = [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines() if l.strip()]
    except (OSError, ValueError):
        return "gate sin fila"
    nombre = os.path.basename(os.path.abspath(project))
    fila = next((f for f in reversed(filas)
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
    `margen`: caracteres que quien llama agrega fuera del cuerpo (etiqueta y marca
    de clase), para que el aviso entero, no solo el cuerpo, quepa en el tope.
    `candados`: parte ya armada por quien llama (register.py), con el resumen y
    el comando de firma; va antes del reporte para sobrevivir al recorte."""
    tope = _TOPE_AVISO_PR - margen
    url = f"https://github.com/{data['pr_repo']}/pull/{data['pr']}"
    head = data["pr_head"][:12]
    ticket = entry.get("ticket") or entry["id"].split("--")[0]
    partes = [f"PR #{data['pr']}", head, ticket, f"PM {entry.get('pm') or '?'}",
              _gate_resumen(entry.get("project") or "", data["pr"], data["pr_head"]),
              f"firma {'+'.join(firmas)}"]
    if candados:
        partes.append(candados)
    partes += [alcance, f"ver reporte {reporte or '?'}", url]
    if decisiones:
        partes.append(f"{'Decisiones fuera del ticket' if mirar else 'decisiones'}: {decisiones}")
    if atrasada:
        partes.append(atrasada)
    if mirar:  # heredado: conserva las tres citas, sin tope de 300
        partes[:0] = ["PR listo para revisión:"]
        partes.append(f"Qué mirar con sesión: {mirar}")
        if root is not None:
            partes.append(f"Preview: python3 {_paths.ruta_nueva("barrido")} preview {root} --pr {data['pr']}")
    partes.append(token)
    texto = " ".join(partes)
    if not mirar:
        for viejo, nuevo in ((f" {alcance}", ""),
                             (str(reporte), reporte.name) if reporte else ("\0", "\0"),
                             (f" decisiones: {decisiones}", ""), (head, head[:7])):
            if len(texto) > tope:
                texto = texto.replace(viejo, nuevo, 1)
        if candados and len(texto) > tope:
            # FIRMA-CON-CANDADOS-OK: el resumen y el comando van enteros; se
            # recorta el resto (y la URL si no caben) antes que el comando.
            cola = f"{candados} {url} {token}"
            if len(cola) > tope:
                cola = f"{candados} {token}"
            cabecera = texto.split(f" {candados} ", 1)[0]
            texto = cabecera[:max(0, tope - len(cola) - 1)].rstrip() + " " + cola
        elif len(texto) > tope:
            cola = f"{url} {token}"
            texto = texto[:max(0, tope - len(cola) - 1)].rstrip() + " " + cola
    return texto[:tope] if not mirar else texto
