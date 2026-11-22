#!/usr/bin/env python3
"""Informe comparativo de eficacia y eficiencia por harness y modelo (ticket COMPARAR-HARNESS).

Solo lectura, sin red y solo stdlib. Lee fuentes ya existentes en la gestión:

- ``<gestion>/inbox/.lanzar/log``: pedidos de dev (lanzamiento, id, sesión, harness).
- ``<gestion>/inbox/.lanzar/*.delivery``: recibos, para emparejar el `reported`.
- ``<gestion>/epic-*/STATUS.md``: estado actual de cada ticket (y su nota).
- ``<gestion>/.sesiones/gates.jsonl``: registros del gate por ticket.
- ``<gestion>/.sesiones/metricas.jsonl`` y ``.sesiones/*/*.jsonl.gz``: una sola
  indexación por id de sesión de modelo, proveedor y tokens.

El harness y el modelo se cruzan en ese índice por id de sesión: un pedido cae
en una sola fila ``(harness, modelo)``. El proveedor declarado en la sesión
archivada da el harness cuando el log no lo trae, para no partir un mismo
harness en dos filas. Si una fuente falta, la celda vale exactamente
``sin dato``, nunca 0; no se ejecuta código de ningún adapter.

La salida es una tabla por (harness, modelo) con mediana, rango y n por celda,
una columna aparte de intervención humana y una conclusión que solo declara
ganador cuando n >= 10 y los rangos no se solapan.
"""
from __future__ import annotations

import argparse
import datetime
import glob
import gzip
import json
import os
import re
import statistics
import sys

SIN_DATO = "sin dato"

# El estado se lee con la misma precedencia que status.py (el más largo gana).
ESTADOS = ("in progress", "reported", "returned", "deferred", "closed", "pending", "dropped")
ENTREGADOS = frozenset({"reported", "closed"})
NO_ENTREGADOS = frozenset({"deferred", "dropped", "returned", "in progress", "pending"})

COLUMNAS = (
    "entrega", "aceptacion_1ra", "gate_verde_1ro", "a_main_sin_dev",
    "tiempo_reported_s", "tokens", "intervenciones",
)
BINARIAS = frozenset(COLUMNAS[:4])
MENOR_ES_MEJOR = frozenset({"tiempo_reported_s", "intervenciones"})

_RE_DEV = re.compile(r"^dev\s", re.IGNORECASE)
_RE_ESTADO = re.compile(r"^([A-Za-z][A-Za-z ]*?)\s+\d{4}-\d{2}-\d{2}")
_RE_FECHA_ESTADO = re.compile(r"\b(reported|closed)\s+(\S+)", re.IGNORECASE)
_RE_CLASE = re.compile(r"^\s*\*\*clase:\*\*\s*(\S+)", re.IGNORECASE | re.MULTILINE)
_RE_DIFF = re.compile(r"^\s*\*\*(?:diff|tamaño del diff|tamano del diff):\*\*\s*(\S+)",
                      re.IGNORECASE | re.MULTILINE)
_RE_MARKER_DEVOLUCION = re.compile(r"devoluci[oó]n\s+t[eé]cnica|devuelta\s+t[eé]cnica", re.IGNORECASE)
_RE_SIN_DEVOLUCION = re.compile(r"sin\s+devoluci[oó]n\s+t[eé]cnica", re.IGNORECASE)
_RE_MARKER_MAIN = re.compile(r"\bmain\b|mergead|integrad", re.IGNORECASE)
_RE_MARKER_MANO = re.compile(r"destrabe|correcci[oó]n\s+a\s+mano|a\s+mano", re.IGNORECASE)
_CLAVES_TOKEN = frozenset((
    "gen_ai.usage.input_tokens", "gen_ai.usage.output_tokens",
    "gen_ai.usage.reasoning.output_tokens", "gen_ai.usage.cache_read.input_tokens",
    "tokens_input", "tokens_output", "tokens_reasoning", "tokens_cache_read",
))


# ---------------------------------------------------------------------------
# Lectura de fuentes (todas abiertas en modo lectura)
# ---------------------------------------------------------------------------
def _jsonl(ruta):
    """Filas JSON de un archivo; ausente o ilegible → [] (nunca se inventa dato)."""
    filas = []
    try:
        with open(ruta, encoding="utf-8") as fh:
            for linea in fh:
                linea = linea.strip()
                if not linea:
                    continue
                try:
                    fila = json.loads(linea)
                except ValueError:
                    continue
                if isinstance(fila, dict):
                    filas.append(fila)
    except OSError:
        pass
    return filas


def _json(ruta):
    """Un objeto JSON de un archivo; ausente o ilegible → None."""
    try:
        with open(ruta, encoding="utf-8") as fh:
            dato = json.load(fh)
        return dato if isinstance(dato, dict) else None
    except (OSError, ValueError):
        return None


def _epoch(texto):
    """Epoch de un ISO con zona; sin zona se asume la local. None si no se entiende."""
    if not texto:
        return None
    try:
        dt = datetime.datetime.fromisoformat(str(texto).strip().replace("Z", "+00:00"))
    except (ValueError, TypeError):
        return None
    if dt.tzinfo is None:
        dt = dt.astimezone()
    return dt.timestamp()


def _celdas(linea):
    """Celdas de una fila de tabla markdown (respeta el pipe escapado)."""
    partes = [c.strip() for c in re.split(r"(?<!\\)\|", linea.strip())]
    if partes and not partes[0]:
        partes = partes[1:]
    if partes and not partes[-1]:
        partes = partes[:-1]
    return [c.replace("\\|", "|") for c in partes]


def _estado_de(celda):
    """Estado del flujo con que abre la celda, o None."""
    texto = celda.strip().strip("*").strip()
    for estado in sorted(ESTADOS, key=len, reverse=True):
        if re.match(re.escape(estado) + r"(?![\w-])", texto, re.IGNORECASE):
            return estado.lower()
    return None


def pedidos(gestion):
    """Solo pedidos de dev del log de lanzamiento."""
    out = []
    for fila in _jsonl(os.path.join(gestion, "inbox", ".lanzar", "log")):
        titulo = str(fila.get("title") or "")
        if _RE_DEV.match(titulo) or str(fila.get("rol") or "").lower() == "dev":
            out.append(fila)
    return out


def estados(gestion):
    """ticket -> lista de {'estado', 'nota', 'fila'} sobre todos los epic-*/STATUS.md."""
    out = {}
    for ruta in sorted(glob.glob(os.path.join(gestion, "epic-*", "STATUS.md"))):
        try:
            with open(ruta, encoding="utf-8") as fh:
                lineas = fh.read().splitlines()
        except OSError:
            continue
        for linea in lineas:
            celdas = _celdas(linea)
            if len(celdas) < 4 or celdas[0] in ("Ticket", ""):
                continue
            if all(re.fullmatch(r"-+", c) for c in celdas):
                continue
            estado = _estado_de(celdas[3])
            ticket = celdas[0].split()[0]
            if estado is None or not ticket:
                continue
            out.setdefault(ticket, []).append({
                "estado": estado, "nota": celdas[3], "fila": " ".join(celdas),
            })
    return out


def gates(gestion):
    """Todas las filas del registro de gates."""
    return _jsonl(os.path.join(gestion, ".sesiones", "gates.jsonl"))


def recibos(gestion):
    """id de pedido -> recibo .delivery, si existe."""
    out = {}
    for ruta in sorted(glob.glob(os.path.join(gestion, "inbox", ".lanzar", "*.delivery"))):
        dato = _json(ruta)
        if dato and dato.get("id"):
            out[str(dato["id"])] = dato
    return out


def _tokens_de_fila(fila):
    """Suma de tokens de una fila de sesión; None si la fuente no los trae."""
    if not fila:
        return None
    valores = []
    for clave in _CLAVES_TOKEN:
        valor = fila.get(clave)
        if isinstance(valor, (int, float)) and not isinstance(valor, bool):
            valores.append(valor)
    return int(sum(valores)) if valores else None


def _modelo_de_fila(fila):
    """(modelo, proveedor) de una fila archivada; (None, None) si no los trae."""
    crudo = fila.get("model")
    if isinstance(crudo, str):
        try:
            crudo = json.loads(crudo)
        except ValueError:
            return None, None
    if not isinstance(crudo, dict):
        return None, None
    return crudo.get("id"), crudo.get("providerID")


def indice_sesiones(gestion):
    """Un único índice por id de sesión: modelo, proveedor y tokens.

    Junta ``metricas.jsonl`` con los ``.gz`` archivados en una sola pasada, así
    que el costo es O(archivos + pedidos) y no O(pedidos × archivos). Lo que
    viene en métricas manda cuando ambas fuentes traen el mismo dato. El
    proveedor declarado en la sesión se propaga por modelo y por prefijo de id
    a las sesiones que no lo traen, para que el harness no se parta en dos
    filas según de qué fuente salga cada dato del mismo pedido.
    """
    idx = {}

    def anadir(sid, datos):
        if not sid:
            return
        actual = idx.setdefault(str(sid), {})
        for clave, valor in datos.items():
            if valor is not None and actual.get(clave) is None:
                actual[clave] = valor

    for pedido in pedidos(gestion):
        anadir(pedido.get("session"), {"harness": pedido.get("harness")})
    for fila in _jsonl(os.path.join(gestion, ".sesiones", "metricas.jsonl")):
        anadir(fila.get("gen_ai.conversation.id"), {
            "modelo": fila.get("gen_ai.request.model"),
            "tokens": _tokens_de_fila(fila),
        })
    for ruta in sorted(glob.glob(os.path.join(gestion, ".sesiones", "*", "*.jsonl.gz"))):
        try:
            with gzip.open(ruta, "rt", encoding="utf-8") as fh:
                for linea in fh:
                    try:
                        obj = json.loads(linea)
                    except ValueError:
                        continue
                    fila = obj.get("fila") or {}
                    if not any(clave in fila for clave in _CLAVES_TOKEN | {"model"}):
                        continue
                    modelo, proveedor = _modelo_de_fila(fila)
                    anadir(fila.get("id"), {
                        "modelo": modelo, "proveedor": proveedor,
                        "tokens": _tokens_de_fila(fila),
                    })
        except (OSError, EOFError):
            continue

    por_modelo = {}
    por_prefijo = {}
    for sid, datos in idx.items():
        if datos.get("proveedor"):
            if datos.get("modelo"):
                por_modelo.setdefault(datos["modelo"], datos["proveedor"])
            por_prefijo.setdefault(str(sid)[:4], datos["proveedor"])
    for sid, datos in idx.items():
        if not datos.get("proveedor"):
            datos["proveedor"] = (por_modelo.get(datos.get("modelo"))
                                  or por_prefijo.get(str(sid)[:4]))
    return idx


def tokens(indice, pedido):
    """Tokens del índice de sesiones; None = fuente ausente (celda «sin dato»)."""
    sid = str(pedido.get("session")) if pedido.get("session") is not None else ""
    return indice.get(sid, {}).get("tokens")


# ---------------------------------------------------------------------------
# Métricas por pedido
# ---------------------------------------------------------------------------
def _fila_status(pedido, estados_por_ticket):
    """Fila del STATUS que corresponde a este pedido (por id, si aparece)."""
    filas = estados_por_ticket.get(str(pedido.get("ticket") or ""), [])
    if not filas:
        return None
    pid = str(pedido.get("id") or "")
    for fila in filas:
        if pid and pid in fila["fila"]:
            return fila
    return filas[-1]


def _gates_del_ticket(pedido, gates_por_ticket):
    filas = list(gates_por_ticket.get(str(pedido.get("ticket") or ""), []))
    filas.sort(key=lambda f: (_epoch(f.get("inicio")) or 0.0, str(f.get("sha") or "")))
    return filas


def _gate_verde(fila):
    if not fila:
        return None
    if str(fila.get("resultado") or "") not in ("ok", "ok-incremental"):
        return 0
    pruebas = fila.get("tests") or {}
    if (pruebas.get("fallidos") or 0) or (pruebas.get("errores") or 0):
        return 0
    return 1


def _reported_epoch(pedido, fila_status, filas_gate, inicio, recibos_por_id):
    """`reported` de ESTE pedido, emparejado por recibo o posterior al lanzamiento.

    El recibo ``.delivery`` identifica el commit y sus gates de entrega; la nota
    del STATUS aporta el `reported` completo cuando lo trae. Solo se acepta un
    candidato que no sea anterior al lanzamiento: así un tiempo negativo es
    imposible por construcción. Sin candidato válido se devuelve None y el
    pedido se descarta y se cuenta aparte.
    """
    candidatos = []
    recibo = recibos_por_id.get(str(pedido.get("id") or ""))
    if recibo:
        ts = _epoch(recibo.get("fecha"))
        if ts is not None:
            candidatos.append(ts)
        commit = str(recibo.get("commit") or "")
        if commit:
            for fila in filas_gate:
                if fila.get("etapa") == "entrega" and str(fila.get("sha") or "") == commit:
                    ts = _epoch(fila.get("inicio"))
                    if ts is not None:
                        candidatos.append(ts)
    if fila_status:
        for m in _RE_FECHA_ESTADO.finditer(fila_status["nota"]):
            ts = _epoch(m.group(2))
            if ts is not None:
                candidatos.append(ts)
    for fila in filas_gate:
        if fila.get("etapa") == "entrega":
            ts = _epoch(fila.get("inicio"))
            if ts is not None:
                candidatos.append(ts)
    validos = [ts for ts in candidatos if inicio is None or ts >= inicio]
    return min(validos) if validos else None


def _intervenciones(pedido, pedidos, fila_status):
    """Retomas (reintentos), devoluciones y correcciones a mano: una columna aparte."""
    ticket = str(pedido.get("ticket") or "")
    total = 0
    for otro in pedidos:
        if str(otro.get("ticket")) == ticket and otro.get("retry") is True:
            total += 1
    if fila_status:
        nota = fila_status["nota"]
        if fila_status["estado"] == "returned":
            total += 1
        total += len(_RE_MARKER_MANO.findall(nota))
    return total


def _clase_diff(pedido, fila_status, filas_gate, metadatos_ticket):
    ticket = str(pedido.get("ticket") or "")
    clase = pedido.get("clase")
    if not clase and filas_gate:
        clase = filas_gate[0].get("clase")
    if not clase:
        clase = metadatos_ticket.get(ticket, {}).get("clase")
    diff = pedido.get("diff") or metadatos_ticket.get(ticket, {}).get("diff")
    return (str(clase).strip() if clase else SIN_DATO,
            str(diff).strip() if diff else SIN_DATO)


def _metadatos_de_tickets(gestion):
    """clase y tamaño de diff declarados en el archivo del ticket, si están."""
    out = {}
    for ruta in sorted(glob.glob(os.path.join(gestion, "epic-*", "tickets", "*.md"))):
        try:
            with open(ruta, encoding="utf-8") as fh:
                texto = fh.read()
        except OSError:
            continue
        datos = {}
        m = _RE_CLASE.search(texto)
        if m:
            datos["clase"] = m.group(1)
        m = _RE_DIFF.search(texto)
        if m:
            datos["diff"] = m.group(1)
        if datos:
            out[os.path.splitext(os.path.basename(ruta))[0]] = datos
    return out


def filas(gestion, clases=None, diffs=None, stats=None):
    """Una fila por pedido de dev, ya filtrada; cada fila trae métricas y grupo."""
    if stats is None:
        stats = {}
    pedidos_todos = pedidos(gestion)
    estados_por_ticket = estados(gestion)
    gates_por_ticket = {}
    for fila in gates(gestion):
        gates_por_ticket.setdefault(str(fila.get("ticket") or ""), []).append(fila)
    indice = indice_sesiones(gestion)
    recibos_por_id = recibos(gestion)
    metadatos = _metadatos_de_tickets(gestion)

    stats.setdefault("pedidos", 0)
    stats.setdefault("tiempos_descartados", 0)
    out = []
    for pedido in pedidos_todos:
        fs = _fila_status(pedido, estados_por_ticket)
        fg = _gates_del_ticket(pedido, gates_por_ticket)
        clase, diff = _clase_diff(pedido, fs, fg, metadatos)
        if clases and clase.lower() not in {c.lower() for c in clases}:
            continue
        if diffs and diff.lower() not in {d.lower() for d in diffs}:
            continue
        stats["pedidos"] += 1

        estado = fs["estado"] if fs else None
        nota = fs["nota"] if fs else ""
        # Las cuatro columnas binarias comparten el mismo conjunto evaluable:
        # hace falta STATUS reconocible y registro de gate. Así el n cuadra
        # dentro de una fila y ninguna celda inventa un 0 por dato ausente.
        evaluable = (estado in ENTREGADOS or estado in NO_ENTREGADOS) and bool(fg)
        if not evaluable:
            entrega = aceptacion = devolucion = verde = None
        else:
            entrega = 1 if estado in ENTREGADOS else 0
            if (estado == "returned" or
                    (_RE_MARKER_DEVOLUCION.search(nota) and not _RE_SIN_DEVOLUCION.search(nota))):
                aceptacion, devolucion = 0, 0
            elif estado == "closed" and _RE_MARKER_MAIN.search(nota):
                aceptacion, devolucion = 1, 1
            else:
                aceptacion, devolucion = 0, 0
            verde = _gate_verde(fg[0])

        inicio = _epoch(pedido.get("ts"))
        reported = _reported_epoch(pedido, fs, fg, inicio, recibos_por_id)
        if estado in ENTREGADOS and reported is None:
            stats["tiempos_descartados"] += 1
        tiempo = int(round(reported - inicio)) if (inicio is not None and reported is not None
                                                   and estado in ENTREGADOS) else None

        sid = str(pedido.get("session")) if pedido.get("session") is not None else ""
        info = indice.get(sid, {})
        harness = str(info.get("proveedor") or pedido.get("harness") or SIN_DATO)
        modelo = str(info.get("modelo") or pedido.get("modelo") or SIN_DATO)

        out.append({
            "ticket": str(pedido.get("ticket") or ""),
            "grupo": (harness, modelo),
            "clase": clase, "diff": diff,
            "valores": {
                "entrega": entrega,
                "aceptacion_1ra": aceptacion,
                "gate_verde_1ro": verde,
                "a_main_sin_dev": devolucion,
                "tiempo_reported_s": tiempo,
                "tokens": tokens(indice, pedido),
                "intervenciones": _intervenciones(pedido, pedidos_todos, fs),
            },
        })
    return out


# ---------------------------------------------------------------------------
# Agregación, formato y conclusión
# ---------------------------------------------------------------------------
def _celda(valores, binaria):
    buenos = [v for v in valores if v is not None and not isinstance(v, bool)]
    if not buenos:
        return {"n": 0, "med": None, "min": None, "max": None, "tasa": None, "binaria": binaria}
    med = statistics.median(buenos)
    return {
        "n": len(buenos), "med": med, "min": min(buenos), "max": max(buenos),
        "tasa": sum(buenos) / len(buenos) if binaria else None, "binaria": binaria,
    }


def _num(valor):
    if isinstance(valor, int) or (isinstance(valor, float) and valor.is_integer()):
        return str(int(valor))
    return f"{valor:.2f}"


def _fmt(celda):
    if celda["n"] == 0:
        return SIN_DATO
    texto = ""
    if celda["binaria"]:
        texto += f"tasa={celda['tasa']:.2f} "
    texto += (f"med={_num(celda['med'])} [{_num(celda['min'])}-{_num(celda['max'])}] "
              f"n={celda['n']}")
    return texto


def tabla(gestion, clases=None, diffs=None, stats=None):
    """Devuelve (grupos, celdas): grupos ordenados y celdas por grupo y columna."""
    agrupado = {}
    for fila in filas(gestion, clases, diffs, stats):
        agrupado.setdefault(fila["grupo"], []).append(fila["valores"])
    grupos = sorted(agrupado)
    celdas = {}
    for grupo in grupos:
        celdas[grupo] = {
            col: _celda([v[col] for v in agrupado[grupo]], col in BINARIAS)
            for col in COLUMNAS
        }
    return grupos, celdas


def conclusiones(grupos, celdas):
    """Una línea por métrica: sin diferencia concluyente salvo n>=10 y rangos disjuntos."""
    salida = []
    for col in COLUMNAS:
        activos = [(g, celdas[g][col]) for g in grupos if celdas[g][col]["n"] > 0]
        if len(activos) < 2:
            salida.append(f"- {col}: sin diferencia concluyente (menos de dos grupos con dato)")
            continue
        if any(c["n"] < 10 for _, c in activos):
            salida.append(f"- {col}: sin diferencia concluyente (n<10)")
            continue
        solapado = any(a["min"] <= b["max"] and b["min"] <= a["max"]
                       for i, (_, a) in enumerate(activos) for _, b in activos[i + 1:])
        if solapado:
            salida.append(f"- {col}: sin diferencia concluyente (rangos se solapan)")
            continue
        mejor = min(activos, key=lambda gc: gc[1]["med"]) if col in MENOR_ES_MEJOR \
            else max(activos, key=lambda gc: gc[1]["med"])
        salida.append(f"- {col}: ganador {mejor[0][0]}/{mejor[0][1]} "
                      f"({col} mediana={_num(mejor[1]['med'])})")
    return salida


def informe(gestion, clases=None, diffs=None):
    """Texto completo del informe (lo que imprime la CLI)."""
    stats = {}
    grupos, celdas = tabla(gestion, clases, diffs, stats)
    titulos = ["harness", "modelo"] + list(COLUMNAS)
    anchos = [max(len(t), *(len(str(g[i])) for g in grupos)) if grupos else len(t)
              for i, t in enumerate(titulos[:2])]
    for col in COLUMNAS:
        anchos.append(max(len(col), *(len(_fmt(celdas[g][col])) for g in grupos)) if grupos else len(col))
    cabecera = "  ".join(t.ljust(anchos[i]) for i, t in enumerate(titulos))
    lineas = [cabecera, "  ".join("-" * a for a in anchos)]
    for grupo in grupos:
        celdas_txt = [_fmt(celdas[grupo][col]) for col in COLUMNAS]
        lineas.append("  ".join([grupo[0].ljust(anchos[0]), grupo[1].ljust(anchos[1])] +
                                [t.ljust(anchos[i + 2]) for i, t in enumerate(celdas_txt)]))
    filtros = []
    if clases:
        filtros.append("clase=" + ",".join(clases))
    if diffs:
        filtros.append("diff=" + ",".join(diffs))
    lineas.append("")
    lineas.append("pedidos de dev considerados: %d" % stats["pedidos"])
    lineas.append("tiempos_reported descartados (sin reported válido posterior al lanzamiento): %d"
                  % stats["tiempos_descartados"])
    lineas.append("filtros: " + (", ".join(filtros) if filtros else "ninguno"))
    lineas.append("")
    lineas.append("## Conclusión")
    lineas.extend(conclusiones(grupos, celdas))
    return "\n".join(linea.rstrip() for linea in lineas) + "\n"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("gestion", help="raíz de gestión (contiene inbox/, epic-*/ y .sesiones/)")
    ap.add_argument("--clase", action="append", help="filtrar por clase de ticket (repetible)")
    ap.add_argument("--diff", action="append", help="filtrar por tamaño de diff declarado (repetible)")
    args = ap.parse_args(argv)
    sys.stdout.write(informe(args.gestion, args.clase, args.diff))
    return 0


if __name__ == "__main__":
    sys.exit(main())
