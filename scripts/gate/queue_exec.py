"""Ejecución de pedidos reclamados, avisos y mecánica del fondo (RUST-42, M-6513).

Movido tal cual desde `gate/queue.py`: `ejecutar` y `_avisar` viven aquí
(llaman a `close.*`, que sigue en Python hasta F6). `queue.py` los
re-exporta, así que `gate_cola._ejecutar` sigue resolviendo.
"""
from __future__ import annotations

import os
import sys

from core.records import GATE_VIVOS as VIVOS  # CORTE-CAPAS-BOARD: capa 0
from core.receipt_contract import (alarma_infra as _alarma, avisar as _avisar_nat,
                                   transicionar as _transicionar)
from gate import gate_status as gate_estado
from worktree import state as nucleo
from worktree import approvals as _aprobaciones

linea_estado = gate_estado.linea_estado  # GATE-ESTADO-UNA-LINEA: el formateador vive en dw.gate_estado


def _avisar(root: str, pedido: dict, estado: str, sha: str,
            causa: str = "") -> str | None:
    """Un aviso por hecho y la vuelta al dev si el gate de entrega salió rojo."""
    if estado == "interrumpido" and _aprobaciones.sin_resultados(pedido, causa):
        return _alarma(root, pedido["id"], pr=pedido.get("pr"), head=pedido.get("head"),
                       sha=pedido.get("sha"), tipo=pedido.get("tipo"), detalle=causa)
    if estado != "ok" and pedido.get("tipo") == "entrega" and pedido.get("request_id"):
        try: _transicionar({"id": pedido["request_id"], "inbox": root, "a": "lanzado", "datos": {}})
        except ValueError: pass  # recibo ajeno o ya materializado: no es este gate
    if estado == "rojo-base": return None  # MAIN-ROJO-UNA-REGLA: espera el arreglo; el dueño ya recibió su aviso único
    if pedido.get("tipo") == "merge" and estado != "ok":
        from worktree import approvals as aprobaciones
        try: return aprobaciones.alarma_merge_rojo(
            root, pedido, estado, causa or pedido.get("detalle"))
        except Exception as exc: print(f"aviso: merge {pedido['id']}: {exc}", file=sys.stderr)
    from core import rust_puente
    _valores = rust_puente.llamar("config", {"op": "board_gate.valores", "proyecto": root})
    if _valores.get("error"):
        raise ValueError(_valores.get("mensaje") or _valores["error"])
    po = _valores["po"]
    etiqueta = "[aviso]" if estado == "ok" and pedido.get("tipo") == "merge" else "[encargo]"
    avisado = dict(pedido)
    if estado not in VIVOS: avisado["estado"] = estado  # drenar avisa con la foto de `corriendo`
    avisado["sha"] = sha
    if causa and not (avisado.get("detalle") or avisado.get("motivo")): avisado["detalle"] = causa
    integra = gate_estado.motor_integra(avisado) if pedido.get("tipo") == "entrega" and estado == "ok" else False  # M-2441: una sola consulta, la misma del sufijo
    texto = f"{etiqueta} {linea_estado(root, avisado, integra=integra)}"
    destinos = [pedido.get("quien"), po if pedido.get("tipo") == "merge" else None]
    destinos = list(dict.fromkeys(d for d in destinos if d))
    resultado = None; clave = {"hecho": "merge", "objeto": "PR %s" % pedido["pr"], "head": "%s · ok" % pedido["head"]} if pedido.get("tipo") == "merge" and estado == "ok" and pedido.get("head") else None
    for buzon in destinos:
        try:
            # GATE-ROJO-DESPIERTA (dueño 12-09): un rojo de entrega pide rehacer y despierta al PM;
            # solo lo verde que ya integra el motor (o un merge ok) va silencioso.
            clase = "estado" if pedido.get("tipo") == "merge" and buzon == po else "resultado" if estado == "ok" and (pedido.get("tipo") != "entrega" or integra) else "tecnico"
            if clase != "estado" and clave:
                hecho, objeto, head = clave["hecho"], clave["objeto"], clave["head"]
            else:
                hecho, objeto, head = None, pedido.get("ticket") or pedido.get("id"), pedido.get("sha")
            resultado = _avisar_nat(root, clase, "gate-cola", texto, pm=pedido.get("quien") if clase != "estado" else None, ticket=pedido.get("id"), pr=pedido.get("pr"), objeto=objeto, head=head, hecho=hecho) or resultado
        except Exception as exc:
            print(f"aviso: no se pudo avisar a {buzon} del gate {pedido['id']}: {exc}", file=sys.stderr)
    return resultado


def _ejecutar_entrega(pedido: dict) -> tuple:
    """Previa de la entrega: la selección sobre el commit del dev; verde da recibo, rojo nombra los tests."""
    from gate import runner as dw_gate
    from worktree import base_red, delivery as dw_entrega
    project, sha = pedido["project"], pedido["sha"]
    destino = dw_gate._destino_entrega(pedido["root"], dw_entrega.pedido_vivo(pedido["root"], pedido["request_id"]))  # GATE-PEDIDO-VIVO
    try:
        dw_gate._gate_entrega(project, sha, destino, ticket=pedido.get("ticket"), pr=pedido.get("pr"),
                              gate_base=pedido.get("gate_base"), clase=pedido.get("clase") or "mejora",
                              espera=pedido.get("espera_s", 0.0), sha_dev=sha)
    except (dw_gate.TopeExcedido, ValueError) as exc:  # GATE-SIN-RECHAZO-POR-CARGA: a tope is infra, never a verdict
        if isinstance(exc, dw_gate.TopeExcedido) or _aprobaciones.sin_resultados(None, str(exc)):
            return "interrumpido", f"{_aprobaciones.SIN_RESULTADOS}: {str(exc).strip()}"
        return base_red.veredicto_rojo(pedido["root"], pedido["request_id"], project, sha, exc)  # ENTREGA-ROJO-DE-BASE
    dw_entrega.completar(pedido["root"], pedido["request_id"], sha)
    return "ok", ""


def continuar_merge(pedido: dict) -> dict:
    """Completa en el worker un merge cuyo regate se encolo (GATE-COLA punto 4).

    Re-resuelve el estado fresco (linea o pedido) y sigue el mismo camino con
    `_pedido`: el regate corre en linea con el turno de la cola, y el cierre +
    aviso ocurren aqui, en el mismo punto. El `.merge.lock` de mergear
    serializa con los merges en vivo (TECNICA-DIRECTA).
    """
    from worktree import close as dw_cierre
    from worktree import merged_pr as pr_mergeada
    from worktree.state import linea_del_pedido
    from core.records import pedidos_de_pr as _pedidos_de_pr
    root = pedido["root"]
    origen = pedido.get("origen") or {}
    comun = dict(db_path=pedido["db_path"], candados_ok=pedido.get("candados_ok"),
                 head=pedido.get("head"), merge_auto=pedido.get("merge_auto", False),
                 _pedido=pedido)
    if "linea" in origen:
        pedidos = [i for i in _pedidos_de_pr(root, pedido["pr"])
                   if linea_del_pedido(root, i) == origen["linea"]]
        if not pedidos:
            if ya := pr_mergeada.constancia_pedido(root, pedido): return {"constancia": ya}
            raise ValueError(f"la línea {origen['linea']} ya no tiene pedidos para el PR #{pedido['pr']}; no se mergeó")
        return dw_cierre._mergear_linea(root, origen["linea"], pedidos, pedido["pr"], **comun)
    if "request_id" in origen:
        return dw_cierre.mergear(root, origen["request_id"], origen.get("pr"), **comun)
    raise ValueError("el pedido de merge no trae origen; no se puede completar")


def _veredicto_cohorte(pedido: dict, verde: bool) -> int:
    """EVENTOS-T1c (MD-7): el veredicto entra como evento; cuántos pedidos de la cohorte lo tomaron."""
    from core import rust_puente
    try: r = rust_puente.llamar("motor", {"op": "gate.veredicto_merge", "root": pedido["root"],
                                           "pr": pedido["pr"], "head": pedido["head"], "verde": verde})
    except (KeyError, RuntimeError) as exc: print(f"aviso: veredicto {pedido.get('id')}: {exc}", file=sys.stderr); return 0
    return int(r.get("cohorte") or 0)


def ejecutar_merge(pedido: dict) -> tuple:
    """Merge encolado: cierra y avisa desde el worker; PR y firmas quedan."""
    from gate import runner as dw_gate
    import gate.queue as _q  # los tests mockean `gate_cola.continuar_merge/_avisar`: resolver aquí
    try:
        res = _q.continuar_merge(pedido)
    except (dw_gate.TopeExcedido, ValueError) as exc:
        detalle = str(exc).strip().splitlines()[0] or "error"
        if isinstance(exc, dw_gate.TopeExcedido) or _aprobaciones.sin_resultados(None, str(exc)):
            return "interrumpido", f"{_aprobaciones.SIN_RESULTADOS}: {detalle}"  # infra (tope too): retried before any notice
        estado = "rojo"
        pedido.update(estado=estado, detalle=detalle, _avisado=True)
        if not _veredicto_cohorte(pedido, False):  # cohorte: aviso, obligación y estado salen de la tabla
            _q._avisar(pedido["root"], pedido, estado, pedido.get("head") or pedido.get("sha") or "", detalle)
    else:
        _veredicto_cohorte(pedido, True)
        if isinstance(res, dict) and res.get("cierre-pendiente") and pedido.get("root"): nucleo.cerrar_pendiente_fila(os.path.dirname(pedido["root"]), pedido["id"], res["cierre-pendiente"])
        return "ok", (f"{nucleo.CIERRE_PENDIENTE} {res['cierre-pendiente']['motivo']}" if isinstance(res, dict) and res.get("cierre-pendiente") else res.get("constancia", "") if isinstance(res, dict) else "")
    return estado, detalle


_ejecutar_merge = ejecutar_merge  # candado: tests vecinos usan el nombre viejo


def _ejecutar(pedido: dict) -> tuple:
    """Corre un pedido reclamado; devuelve (estado, detalle). Nunca lanza."""
    from gate import runner as dw_gate
    tipo = pedido.get("tipo")
    try:
        dw_gate.verificar_head(pedido)  # antes de cada fase; el cupo se libera al volver
        if tipo == "entrega":
            return _ejecutar_entrega(pedido)
        if tipo == "merge":
            return ejecutar_merge(pedido)
        return "error", f"tipo de gate desconocido: {tipo!r}"
    except dw_gate.HeadMovido as exc:
        return "reemplazado", str(exc)
    except Exception as exc:
        return "error", str(exc).strip().splitlines()[0] if str(exc).strip() else "error"
