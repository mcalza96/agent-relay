"""Estado de un gate en una línea: el único formateador y la CLI de solo lectura.

`linea_estado` arma la línea de la fila de la cola y, si el gate terminó, de su
fila en `gates.jsonl` (por `gate_id`; sin él, sha + inicio ≥ encolado). La cola
se lee con `gate_cola._leer` y el resultado con `dw.gate._filas_gate`: este
módulo no agrega lectores. `gate_cola` y `dw.aprobaciones` solo lo llaman.
"""
from __future__ import annotations

import os
import sys
import time
from datetime import datetime

from core import reposo


def _raiz_estado(gestion: str) -> str:
    """Acepta la raíz de la gestión, su buzón `inbox` o su carpeta `.sesiones`."""
    gest = os.path.normpath(str(gestion))
    return os.path.dirname(gest) if os.path.basename(gest) in ("inbox", ".sesiones") else gest


def _una_linea(texto: object, ancho: int = 90) -> str:
    """Un solo renglón: sin saltos y cortado si viene de un traceback."""
    plano = " ".join(str(texto).split())
    return plano if len(plano) <= ancho else plano[:ancho - 1] + "…"


def _fila_resultado(gestion: str, pedido: dict) -> dict | None:
    """La fila terminada: por `gate_id`; sin él, por sha + inicio ≥ encolado."""
    from gate import runner as dw_gate
    try:
        filas = dw_gate._filas_gate(pedido.get("project") or gestion)  # único lector
    except Exception:
        filas = dw_gate._filas_gate(gestion)
    id_gate = pedido.get("id")
    candidatas = [f for f in filas if id_gate and f.get("gate_id") == id_gate]
    if not candidatas:
        sha = (pedido.get("sha") or "").lower()
        encolado = pedido.get("encolado") or ""
        candidatas = [f for f in filas
                      if sha and (f.get("sha_dev") or f.get("sha") or "").lower() == sha
                      and (not encolado or (f.get("inicio") or "") >= encolado)]
    return max(candidatas, key=lambda f: f.get("inicio") or "") if candidatas else None


def motor_integra(pedido: dict) -> bool:
    """MOTOR-ENCENDER: única consulta a si el motor integra la entrega del pedido.

    La comparten el sufijo del texto y la clase del aviso, para no preguntar dos veces.
    """
    if not pedido.get("project"):
        return False
    from core import receipt_contract as contrato
    try:
        return contrato.leer(pedido["project"]).get("motor") is True
    except (OSError, ValueError):
        return False


def _sufijo_entrega(pedido: dict, integra: bool | None = None) -> str:
    """MOTOR-ENCENDER: cierre informativo de la entrega ok, en un solo punto."""
    if (motor_integra(pedido) if integra is None else integra):
        return "verde; el motor integra"
    return "integra y lanza el siguiente"


def linea_estado(gestion: str, pedido: dict, *, integra: bool | None = None) -> str:
    """Una línea para un gate: vivos (lugar/espera) y terminados (tests/fallo)."""
    from gate.queue import VIVOS, _leer, _orden  # lector único de la cola
    gest = _raiz_estado(gestion)
    id_gate = pedido.get("id") or "?"
    que = pedido.get("tipo") or "?"
    if pedido.get("pr") is not None:
        que += f" PR #{pedido['pr']}"
    if pedido.get("ticket"):
        que += f" {pedido['ticket']}"
    cabecera = f"{id_gate} {que} ({pedido.get('quien') or 'sin-dueno'})"
    estado = pedido.get("estado") or "?"
    ahora = time.time()
    if estado in VIVOS:
        vivos = sorted((p for p in _leer(gest) if p.get("estado") in VIVOS), key=_orden)
        lugar = next((n for n, p in enumerate(vivos, 1)
                      if p.get("id") == id_gate), 1)
        espera = reposo.minutos_despierto(pedido.get("encolado_ts", ahora), ahora) * 60
        if estado == "encolado":
            return (f"{cabecera}: encolado, lugar {lugar} de {len(vivos)}, "
                    f"espera {espera:.0f} s")
        inicio = pedido.get("inicio_ts")
        if inicio is None:
            try:
                inicio = datetime.fromisoformat(pedido["inicio"]).timestamp()
            except (KeyError, TypeError, ValueError):
                inicio = ahora
        hace = reposo.minutos_despierto(inicio, ahora) * 60
        espera = pedido.get("espera_s", reposo.minutos_despierto(
            pedido.get("encolado_ts", inicio), inicio) * 60)
        return f"{cabecera}: corriendo hace {hace:.0f} s (espera {espera:.0f} s)"

    # Pedido que no viene de la cola (sin `encolado`): conserva el formato
    # compacto que el aviso de entrega ya emitía, sin fila que enriquecer.
    if pedido.get("tipo") == "entrega" and not pedido.get("encolado"):
        linea = f"gate {id_gate} {estado}: entrega sobre {(pedido.get('sha') or '')[:12]}"
        return linea + (f": {_sufijo_entrega(pedido, integra)}" if estado == "ok" else "")

    partes = [f"{cabecera}: {estado}"]
    fila = _fila_resultado(gest, pedido)
    if fila:
        tests = fila.get("tests") or {}
        corridos = tests.get("corridos", tests.get("tests"))
        resumen = f"{corridos} tests" if corridos else ""
        fallos = [str(f) for f in (fila.get("fallos") or tests.get("nombres") or [])]
        if fallos:
            nombres = ", ".join(_una_linea(n, 70) for n in fallos[:2])
            if len(fallos) > 2:
                nombres += f" y {len(fallos) - 2} más"
            texto_fallos = f"{len(fallos)} fallo{'s' if len(fallos) != 1 else ''}: {nombres}"
            resumen = f"{resumen}, {texto_fallos}" if resumen else texto_fallos
        if resumen:
            partes.append(resumen)
        dur = fila.get("duracion_s") or fila.get("total_s")
        esp = fila.get("espera_s", pedido.get("espera_s"))
        if isinstance(dur, (int, float)) or isinstance(esp, (int, float)):
            partes.append(f"{float(dur or 0):.0f} s (espera {float(esp or 0):.0f} s)")
        sha = fila.get("sha_dev") or fila.get("sha") or pedido.get("sha") or ""
        if sha:
            partes.append(sha[:12])
        if fila.get("log"):
            partes.append(f"log {fila['log']}")
        detalle = (fila.get("motivo") or fila.get("detalle")
                   or pedido.get("detalle") or pedido.get("motivo") or "")
    else:
        sha = pedido.get("sha") or ""
        if sha:
            partes.append(sha[:12])
        detalle = pedido.get("detalle") or pedido.get("motivo") or ""
    if detalle:
        partes.append(_una_linea(detalle))
    linea = " · ".join(partes)
    if estado == "ok" and pedido.get("tipo") == "entrega":
        linea += f": {_sufijo_entrega(pedido, integra)}"  # MOTOR-ENCENDER: mismo cierre, un solo punto
    return linea


def _pedido_por_clave(pedidos: list, clave: str) -> dict | None:
    """G-NNN por id; PR-N por PR; cualquier otra clave por ticket (el más reciente)."""
    if clave.startswith("G-"):
        encontrados = [p for p in pedidos if p.get("id") == clave]
    elif clave.startswith("PR-"):
        encontrados = [p for p in pedidos if str(p.get("pr")) == clave[3:]]
    else:
        encontrados = [p for p in pedidos if p.get("ticket") == clave]
    if not encontrados:
        return None
    return max(encontrados,
               key=lambda p: (p.get("seq") or 0, p.get("encolado_ts") or 0))


def _cmd_estado(argv: list[str]) -> int:
    """Solo lectura: una línea por clave, o vivos + 5 últimas terminadas."""
    from gate.queue import VIVOS, _leer, _orden  # lector único de la cola
    if not argv:
        print("uso: relay gate_cola estado <gestion> [G-NNN | PR-N | TICKET]…",
              file=sys.stderr)
        return 2
    gest = _raiz_estado(argv[0])
    pedidos = _leer(gest)
    claves = argv[1:]
    if claves:
        salida = 0
        for clave in claves:
            pedido = _pedido_por_clave(pedidos, clave)
            if pedido is None:
                print(f"{clave}: sin gate")
                salida = 2
            else:
                print(linea_estado(gest, pedido))
        return salida
    vivos = sorted((p for p in pedidos if p.get("estado") in VIVOS), key=_orden)
    terminados = sorted((p for p in pedidos if p.get("estado") not in VIVOS),
                        key=lambda p: (p.get("fin") or p.get("encolado") or ""),
                        reverse=True)[:5]
    for pedido in vivos + terminados:
        print(linea_estado(gest, pedido))
    return 0 if vivos or terminados else 2


def main(argv=None) -> int:
    """El puente de una línea llama a main(argv) al correr como script."""
    return 0
