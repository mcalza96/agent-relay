"""MOTOR-RECONCILIAR: cierra todo recibo abierto cuyo commit ya está en origin/main.

Una sola primitiva de cierre, la que ya existe: `cierre.close` para el pedido
suelto y `lineas.close_line` para la línea completa. No hay cierre nuevo, ni
fetch propio, ni reloj, ni proceso, ni nombre de harness: compara contra el
`origin/main` que el fondo ya trae.

`SIEMPRE` la exime del interruptor `motor`: reconciliar un merge que ya ocurrió
en git no es trabajo optativo. El gancho de escritura del recibo y la pasada
del fondo son los dos eventos que la despiertan.
"""
from __future__ import annotations

from core import main as refmain
from worktree import close as cierre; from worktree import lines as lineas; from worktree import state as nucleo

ORDEN = 20
SIEMPRE = True
MAIN = refmain.REF
CANDIDATOS = ("pr_head", "linea_integrada", "commit")


def _en_main(project: str, valor: str) -> str | None:
    """SHA canónico de `valor` si es ancestro del origin/main ya presente."""
    try:
        sha = nucleo._commit(project, valor)
        return sha if nucleo._ancestor(project, sha, MAIN) else None
    except (ValueError, OSError, AssertionError):
        # Sin git concluyente no hay hecho que reconciliar: el recibo queda igual
        # y la pasada siguiente lo retoma. AssertionError cubre el entorno de
        # pruebas unitarias, donde lanzar un proceso está prohibido.
        return None


def _sha_integrado(project: str, data: dict) -> str | None:
    """Primera punta integrada, en orden: PR, integración en línea, commit entregado."""
    for clave in CANDIDATOS:
        valor = data.get(clave)
        if isinstance(valor, str) and valor:
            sha = _en_main(project, valor)
            if sha:
                return sha
    return None


def _cerrado_sin_merge(data: dict) -> dict | None:
    """PR terminal sin merge de esta entrega: se descarta por el chokepoint.

    El reconciliador solo cierra merge ya ocurridos en git; una PR cerrada sin
    merge no tiene commit que reconciliar y conserva el comportamiento previo:
    pasa por `descartar`, con su motivo. Sin identidad de PR verificable no se
    toca el recibo y se retoma después.
    """
    if data.get("status") not in ("delivered", "verified") or "pr" not in data:
        return None
    nombre = data.get("pr_repo")
    if not isinstance(nombre, str) or not nombre:
        return None
    import worktree.pr_watch as pr_watch

    try:
        cerrados = pr_watch._pulls_de_entrega(data["project"], nombre, data)
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return None
    pr = cerrados[0] if cerrados else None
    return pr if pr and pr.get("state") == "closed" and not pr.get("merged_at") else None


def _en_gracia(data: dict) -> bool:
    """Un merge recién hecho lo está cerrando `mergear`: esta pasada no lo toca."""
    mergeado = data.get("merged_at") or (data.get("observado") or {}).get("merged_at")
    if not mergeado:
        return False
    import worktree.pr_watch as pr_watch
    import core.thresholds as umbrales

    gracia = umbrales.leer(data.get("project"))["gracia_cierre_min"]
    return pr_watch._reciente(mergeado, gracia)


def _punta_de_linea(root: str, nombre: str, id: str) -> bool:
    """Con PR en la línea, solo el recibo que trae el `pr_head` cierra la línea."""
    for dato in lineas.line_requests(root, nombre):
        if dato.get("pr_head"):
            return dato.get("id") == id
    return True


def aplica(root: str, entry: dict, data: dict) -> bool:
    if data.get("status") not in ("delivered", "verified"):
        return False
    if _cerrado_sin_merge(data):
        return True
    if not _sha_integrado(entry["project"], data) or _en_gracia(data):
        return False
    nombre = data.get("linea") or entry.get("linea")
    return not nombre or _punta_de_linea(root, nombre, data["id"])


def avanzar(root: str, entry: dict, data: dict) -> None:
    pr = _cerrado_sin_merge(data)
    if pr is not None:
        from pathlib import Path
        import worktree.pr_watch as pr_watch

        pr_watch._descartar_por_chokepoint(Path(root), data, pr)
        return
    sha = _sha_integrado(entry["project"], data)
    nombre = data.get("linea") or entry.get("linea")
    if nombre:
        lineas.close_line(root, nombre, sha, "")
    else:
        cierre.close(root, data["id"], sha, "")
