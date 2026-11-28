"""GATE-TRANSITORIO-REENCOLA: un fallo pasajero del gate se reencola hasta N veces.

Una sola clasificación «transitorio»: hijo sin veredicto o worker muerto a mitad
de corrida (estado `interrumpido`). Se reencola con `reintentos` bien contado;
agotado el tope queda terminal y el llamador avisa una vez. Sin reloj propio.
"""
from __future__ import annotations

import contextlib
import time

import umbrales

SIN_VEREDICTO = "sin veredicto"
FOTO_VIEJA = "cambió durante el gate"


def clasificar(estado: str, detalle: str = "") -> str:
    """`error` por hijo sin veredicto es transitorio: pasa a `interrumpido`."""
    return "interrumpido" if estado == "error" and SIN_VEREDICTO in (detalle or "") else estado


def reencolar(gestion: str, pedido: dict) -> dict:
    """Copia el pedido a la cola como `encolado` con `reintentos` + 1."""
    import gate_cola as gc
    with gc._bloqueo(gestion):
        pedidos = gc._leer(gestion)
        seq = max([p.get("seq", 0) for p in pedidos] + [0]) + 1
        nuevo = {k: v for k, v in pedido.items()
                 if k not in ("id", "seq", "estado", "inicio_ts", "inicio", "dueno", "drenador",
                              "fin", "espera_s", "avisado_tope", "motivo", "detalle")}
        nuevo.update(id=f"G-{seq}", seq=seq, estado="encolado", encolado_ts=time.time(),
                     encolado=gc._ahora_iso(), reintentos=pedido.get("reintentos", 0) + 1,
                     reencolado_de=pedido.get("id"), reencolado=True)
        pedidos.append(nuevo)
        gc._escribir(gestion, pedidos)
        return dict(nuevo)


def _vivo_de(gestion: str, pedido: dict) -> dict | None:
    """Otra fila viva del mismo `request_id` (no se duplica un registro en vuelo)."""
    import gate_cola as gc
    return next((dict(p) for p in gc._leer(gestion)
                 if p.get("id") != pedido.get("id") and p.get("tipo") == "registro"
                 and p.get("request_id") == pedido.get("request_id")
                 and p.get("estado") in gc.VIVOS), None)


def _head_vigente(pedido: dict) -> str | None:
    import pr_watch
    try:
        return pr_watch.pull_identity(pedido["project"], pedido["pr"])["pr_head"]
    except Exception:
        return None


def _arbol(project: str, sha: str) -> str:
    import subprocess
    return subprocess.run(["git", "-C", project, "rev-parse", f"{sha}^{{tree}}"], check=True,
                          capture_output=True, text=True).stdout.strip()


def _firmas(pedido: dict, actual: str) -> dict:
    """Firmas que siguen valiendo para `actual` (fail-closed: ante duda, ninguna)."""
    datos = pedido.get("data") or {}
    firmas = {"candados_ok": datos.get("candados_ok"), "sin_rojo": pedido.get("excepcion"),
              "estado_ok": pedido.get("estado_ok") or datos.get("estado_ok")}
    viejo = pedido.get("sha")
    if actual == viejo:
        return firmas
    try:
        if _arbol(pedido["project"], viejo) == _arbol(pedido["project"], actual):
            return firmas
    except Exception:
        pass
    # Árbol distinto o no calculable: solo vale `candados_ok` si borra lo mismo.
    import candados
    try:
        base = pedido.get("gate_base") or "origin/main"
        igual = ({x[1:] for x in candados.removed_net(pedido["project"], base, viejo)}
                 == {x[1:] for x in candados.removed_net(pedido["project"], base, actual)})
    except Exception:
        igual = False
    return {"candados_ok": firmas["candados_ok"] if igual else None,
            "sin_rojo": None, "estado_ok": None}


def _anotar(gestion: str, pedido_id: str, texto: str) -> None:
    import gate_cola as gc
    with gc._bloqueo(gestion):
        pedidos = gc._leer(gestion)
        for p in pedidos:
            if p.get("id") == pedido_id:
                p["detalle"] = f"{p.get('detalle') or ''}; {texto}".lstrip("; ")
        gc._escribir(gestion, pedidos)


def _reemplazar_registro(gestion: str, pedido: dict, actual: str) -> dict | None:
    """Registro nuevo sobre el head vigente por la entrada única `register_pr`."""
    import gate_cola as gc
    import subprocess
    from dw import registro as dw_registro
    project = pedido["project"]
    for ref in ("main", f"pull/{pedido['pr']}/head"):  # el head nuevo debe existir local
        subprocess.run(["git", "-C", project, "fetch", "origin", ref], capture_output=True)
    try:
        res = dw_registro.register_pr(pedido["root"], pedido["request_id"], pedido["pr"],
                                      actual, **_firmas(pedido, actual))
    except ValueError as exc:
        _anotar(gestion, pedido["id"], f"reemplazo rechazado: {exc}")
        return None
    nuevo_id = res.get("gate_pedido")
    with gc._bloqueo(gestion):
        pedidos = gc._leer(gestion)
        for p in pedidos:
            if p.get("id") == nuevo_id and p.get("id") != pedido.get("id"):
                p.update(reencolado_de=pedido.get("id"), reencolado=True,
                         reintentos=pedido.get("reintentos", 0) + 1)
                gc._escribir(gestion, pedidos)
                return dict(p)
    return dict(res)


def reintentar(gestion: str, pedido: dict) -> dict | None:
    """Pedido transitorio con reintentos por gastar: lo reencola y lo devuelve.

    Transitorio: `interrumpido`, o un `registro` en `error` por foto vieja (el
    recibo o el head cambió durante el gate). None si no lo es o se agotó el tope
    (el llamador avisa una vez)."""
    registro = pedido.get("tipo") == "registro"
    foto = (registro and pedido.get("estado") == "error"
            and FOTO_VIEJA in (pedido.get("detalle") or ""))
    if pedido.get("estado") != "interrumpido" and not foto:
        return None
    actual = None
    if registro:
        if pedido.get("estado") == "interrumpido":
            if (vivo := _vivo_de(gestion, pedido)) is not None:
                return vivo
            actual = _head_vigente(pedido)
            foto = actual is not None and actual != pedido.get("sha")
        else:
            actual = _head_vigente(pedido)
            if actual is None:
                return None
    tope = umbrales.registro_foto_vieja_max if foto else umbrales.gate_reintentos_max
    if pedido.get("reintentos", 0) >= tope:
        return None
    if foto:
        return _reemplazar_registro(gestion, pedido, actual)
    return reencolar(gestion, pedido)


def recoger(gestion: str) -> None:
    """`check`: corriendo con dueño y drenador muertos se reencola y se despierta al drenador."""
    import gate_cola as gc
    from drenaje_fondo import despertar
    with contextlib.suppress(Exception):
        if any(x[1] == "encolado" for x in gc.reclamar_huerfanos(gestion)):
            despertar(gestion)
