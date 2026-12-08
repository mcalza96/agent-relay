"""Ejecución de pedidos reclamados, avisos y mecánica del fondo (RUST-42, M-6513).

Movido tal cual desde `gate/queue.py`: `ejecutar` y `_avisar` viven aquí
(llaman a `close.*`, que sigue en Python hasta F6), más el argv del
drenador (`_argv_drenar`). `queue.py` los
re-exporta, así que `gate_cola._ejecutar` sigue resolviendo.
"""
from __future__ import annotations

import os
import sys

from core.records import GATE_VIVOS as VIVOS  # CORTE-CAPAS-BOARD: capa 0
from gate import gate_status as gate_estado
from messaging.store import proyectar_recibo
from worktree import state as nucleo
from worktree import approvals as _aprobaciones
from messaging import routing as ruteo

linea_estado = gate_estado.linea_estado  # GATE-ESTADO-UNA-LINEA: el formateador vive en dw.gate_estado


# `encolar` lanza el drenador ya (G-786 esperó 1218 s con 0 gates corriendo).
def _argv_drenar(vacias: int) -> list[str]:
    import core.paths
    return [sys.executable, str(core.paths.ruta_vieja("relay")), "gate_cola", "drenar", str(vacias)]  # entrada única (incidente 2026-12-01)


def _avisar(root: str, pedido: dict, estado: str, sha: str,
            causa: str = "") -> str | None:
    """Un aviso por hecho y la vuelta al dev si el gate de entrega salió rojo."""
    if estado == "interrumpido" and _aprobaciones.sin_resultados(pedido, causa):
        return _aprobaciones.alarma_infra_interrumpida(root, pedido, causa)
    if estado != "ok" and pedido.get("tipo") == "entrega" and pedido.get("request_id"):
        try: proyectar_recibo(root, pedido["request_id"], "lanzado")
        except ValueError: pass  # recibo ajeno o ya materializado: no es este gate
    if estado == "rojo-base": return None  # MAIN-ROJO-UNA-REGLA: espera el arreglo; el dueño ya recibió su aviso único
    if pedido.get("tipo") == "merge" and estado != "ok":
        from worktree import approvals as aprobaciones
        try: return aprobaciones.alarma_merge_rojo(
            root, pedido, estado, causa or pedido.get("detalle"))
        except Exception as exc: print(f"aviso: merge {pedido['id']}: {exc}", file=sys.stderr)
    import messaging.mailbox as inbox
    import core.roles as roles
    etiqueta = "[aviso]" if estado == "ok" and pedido.get("tipo") == "merge" else "[encargo]"
    avisado = dict(pedido)
    if estado not in VIVOS: avisado["estado"] = estado  # drenar avisa con la foto de `corriendo`
    avisado["sha"] = sha
    if causa and not (avisado.get("detalle") or avisado.get("motivo")): avisado["detalle"] = causa
    integra = gate_estado.motor_integra(avisado) if pedido.get("tipo") == "entrega" and estado == "ok" else False  # M-2441: una sola consulta, la misma del sufijo
    texto = f"{etiqueta} {linea_estado(root, avisado, integra=integra)}"
    destinos = [pedido.get("quien"), roles.po(root) if pedido.get("tipo") == "merge" else None]
    destinos = list(dict.fromkeys(d for d in destinos if d))
    resultado = None; clave = ruteo.hecho_merge(pedido["pr"], pedido["head"], "ok") if pedido.get("tipo") == "merge" and estado == "ok" and pedido.get("head") else None
    for buzon in destinos:
        try:
            clase = "estado" if pedido.get("tipo") == "merge" and buzon == roles.po(root) else "tecnico" if pedido.get("tipo") == "entrega" and estado == "ok" and not integra else "resultado" if pedido.get("tipo") == "entrega" or estado == "ok" else "tecnico"
            resultado = ruteo.enviar(root, clase, "gate-cola", texto, pm=pedido.get("quien") if clase != "estado" else None, ticket=pedido.get("id"), pr=pedido.get("pr"), **(clave if clase != "estado" and clave else dict(objeto=pedido.get("ticket") or pedido.get("id"), head=pedido.get("sha")))) or resultado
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
    import core.rust_puente as puente
    binario, head = puente._binario(), pedido.get("head") or pedido.get("sha") or ""
    if binario is None or not pedido.get("pr") or not pedido.get("root") or len(head) != 40 \
            or not all(c in "0123456789abcdef" for c in head): return 0
    argv = [str(binario), "gate", "terminado", str(pedido["root"]), "--pr", str(pedido["pr"]),
            "--head", head, "--verde" if verde else "--rojo"]
    try: proc = puente._ejecutar(argv, timeout=30)
    except Exception as exc: print(f"aviso: gate terminado {pedido.get('id')}: {exc}", file=sys.stderr); return 0
    if proc.returncode: print(f"aviso: gate terminado {pedido.get('id')}: {proc.stderr.strip()[-300:]}", file=sys.stderr); return 0
    try: return int(proc.stdout.strip() or 0)
    except ValueError: return 0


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
