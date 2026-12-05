"""Ejecución de pedidos reclamados, avisos y mecánica del fondo (RUST-42, M-6513).

Movido tal cual desde `gate/queue.py`: `ejecutar` y `_avisar` viven aquí
(llaman a `close.*`, que sigue en Python hasta F6), más la mecánica
DRENAR-SOLO-FONDO (`es_fondo`, `rechazar`, `_argv_drenar`). `queue.py` los
re-exporta, así que `gate_cola._ejecutar` sigue resolviendo.
"""
from __future__ import annotations

import os
import sys

from core.records import GATE_VIVOS as VIVOS  # CORTE-CAPAS-BOARD: capa 0
from core import rust_puente
from gate import gate_status as gate_estado
from messaging.store import proyectar_recibo
from worktree import state as nucleo
from worktree import approvals as _aprobaciones
from messaging import routing as ruteo

linea_estado = gate_estado.linea_estado  # GATE-ESTADO-UNA-LINEA: el formateador vive en dw.gate_estado


# DRENAR-SOLO-FONDO (RUST-42): decidió el binario (`drenar.is_fondo`); la
# mecánica (asegurar el drenador) se queda aquí, con el llamador. Vive en
# este módulo (y no en `queue.py`): el contrato del núcleo
# (`test_cero_menciones_en_el_nucleo`) prohíbe literales de lenguaje en
# `gate/queue.py`, y `queue.py` los re-exporta igual que `ejecutar`/`_avisar`.
FONDO_ARGV = "--fondo"
FONDO_SCRIPT = "barrido.py"
FONDO_RELAY = "relay.py"          # ESTRUCTURA-ENTRADAS-RELAY: entrada fija
FONDO_COMANDO = "barrido"         # el nombre de comando no se traduce
MENSAJE_SOLO_FONDO = (
    "[drenar] la cola la drena solo el fondo: el job de launchd "
    "`relay.py barrido --fondo`. Un dev se encola y listo; no corre avanzar ni "
    "drenar desde su sesión (sus gates hijos mueren al cerrarla).")


def es_fondo(argv=None) -> bool:
    """True solo para el argv del job de fondo; nunca mira variables de harness."""
    argv = list(sys.argv if argv is None else argv)
    if not argv:
        return False
    return bool(rust_puente.llamar("gate_cola", {"op": "drenar.is_fondo", "argv0": argv[0],
                                                 "resto": argv[1:]})["fondo"])


def rechazar(fondo: bool) -> bool:
    """Guard del núcleo: False (con mensaje) si el llamador no es el fondo."""
    if fondo:
        return True
    print(MENSAJE_SOLO_FONDO, file=sys.stderr)
    return False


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
    from worktree.batch import linea_del_pedido
    from worktree.register import _pedidos_de_pr
    root = pedido["root"]
    origen = pedido.get("origen") or {}
    pedido["base"] = dw_cierre.turno_fila(pedido)  # fuera de .merge.lock: F de adelante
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
        _q._avisar(pedido["root"], pedido, estado, pedido.get("head") or pedido.get("sha") or "", detalle)
    else:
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
