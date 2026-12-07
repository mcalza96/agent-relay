"""Preview record and PR-head readers; registration itself is native (`relay dev_worktree registrar-pr`)."""
from __future__ import annotations

import json
from worktree.pr_boundary import _exigir_frontera  # noqa: F401  re-export: el módulo de cierre lo importa de aquí
from core import receipt_contract as _contrato
from worktree.state import _commit, _entry, _integrated, git, receipt  # noqa: F401  `git`: los tests lo parchean aquí
from messaging.store import proyectar_recibo
from core.records import pedidos_de_pr  # CORTE-CAPAS-MAILBOX: capa 0


MOTIVO_SHA_REVISADO = "el SHA revisado no corresponde al head real del PR"


def _pr_viejo_cerrado_sin_mergear(entry: dict, viejo: int, repo: str) -> bool:
    """El PR viejo está CLOSED y sin mergear en GitHub (vía `pr_watch.gh`).

    `pull_identity` descarta el estado, así que se lee `pulls/{n}` directo;
    la pertenencia al repo de origin ya la validó `pull_identity`.
    """
    import worktree.pr_watch as pr_watch
    raw = json.loads(pr_watch.gh(entry["project"], "api", f"repos/{repo}/pulls/{viejo}"))
    if not isinstance(raw, dict):
        raise ValueError("respuesta de PR inválida")
    return (raw.get("state") == "closed" and raw.get("merged") is not True
            and not raw.get("merged_at"))


def _pr_registration(entry: dict, data: dict, pr: int, sha: str | None = None,
                     branch: str | None = None, *, require_open: bool = False) -> dict:
    import worktree.pr_watch as pr_watch
    if any(data.get(key) != entry.get(key) for key in
           ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega no corresponde al lanzamiento")
    if data.get("status") != "delivered":
        raise ValueError("solo una entrega pendiente admite registrar PR o preview")
    reemplazo = None
    if "pr" in data and data["pr"] != pr:
        viejo = data["pr"]
        identidad_vieja = pr_watch.pull_identity(entry["project"], viejo)
        if not _pr_viejo_cerrado_sin_mergear(entry, viejo, identidad_vieja["pr_repo"]):
            # RELEVO-PR-SIN-DESCARTE: el mismo head identifica al relevo y exime
            # de cerrar la PR anterior. Sin identidad verificable de la PR nueva
            # se falla cerrado con el mensaje de siempre.
            try:
                mismo_head = (pr_watch.pull_identity(entry["project"], pr)["pr_head"]
                              == identidad_vieja["pr_head"])
            except (ValueError, OSError, KeyError, TypeError, AttributeError, AssertionError):
                mismo_head = False
            if not mismo_head:
                raise ValueError(f"cierra el PR #{viejo} primero; "
                                 "ya existe un PR distinto registrado y no se sobrescribe")
        reemplazo = viejo
    observed = (pr_watch.pull_identity(entry["project"], pr, require_open=True)
                if require_open else pr_watch.pull_identity(entry["project"], pr))
    if reemplazo is not None:
        observed["pr_reemplazado"] = reemplazo
    if data.get("pr_repo", observed["pr_repo"]).lower() != observed["pr_repo"].lower():
        raise ValueError("ya existe otro repositorio registrado; no se sobrescribe")
    git(entry["project"], "check-ref-format", "--branch", observed["pr_branch"])
    if branch is not None and branch != observed["pr_branch"]:
        raise ValueError("la rama indicada no corresponde al PR real")
    if sha is not None and _commit(entry["project"], sha) != observed["pr_head"]:
        raise ValueError(MOTIVO_SHA_REVISADO)
    if data.get("reubicando"):
        raise ValueError("reubicación en curso; termina con reubicar --continuar o --abortar")
    if require_open:
        # El PM verificó la entrega al registrar este HEAD. Aquí se comprueba su vigencia.
        if data.get("pr_head") != observed["pr_head"]:
            raise ValueError("el head del PR cambió o falta; el PM debe registrar-pr tras revisarlo")
        return observed
    pr_head = _commit(entry["project"], observed["pr_head"])
    try:
        _integrated(entry, pr_head, data["commit"])
    except ValueError as exc:
        if entry.get("linea"):
            raise ValueError(
                f"el head del PR no contiene la entrega {entry['id']}; intégrala a la línea "
                f"{entry['linea']} con `{_contrato.HERRAMIENTA} integrar` y registra el PR por línea con "
                f"`{_contrato.HERRAMIENTA} registrar-pr --linea {entry['linea']}`") from exc
        raise ValueError(f"el head del PR no contiene la entrega; reubícala con {_contrato.HERRAMIENTA} reubicar "
                         "y abre el PR desde la rama del pedido") from exc
    return observed


def _preview_pr(entry, data, pr, pr_branch, *, require_open=False):
    if "pr" not in data:
        raise ValueError("el PM debe registrar-pr antes del preview")
    number = data["pr"] if pr is None else pr
    observed = _pr_registration(entry, data, number, branch=pr_branch, require_open=require_open)
    if data.get("pr_head", observed["pr_head"]) != observed["pr_head"]:
        raise ValueError("el head del PR cambió; el PM debe registrar-pr tras revisarlo")
    return observed


_pedidos_de_pr = pedidos_de_pr  # CORTE-CAPAS-MAILBOX: única definición, en core.records


def head_de_pr(root: str, pr: int) -> str | None:
    """Único lector de «el head a mergear de la PR N» (MERGE-HEAD-DE-LA-PR).

    Lee el `pr_head` de los recibos `delivered` de la PR. Sin ninguno, devuelve
    None (firma anterior al registro o recibo legado): la conducta de hoy se
    mantiene. Con todos iguales, devuelve ese head. Dos heads distintos, o un
    pedido sin `pr_head` junto a otro con él, fallan cerrado: nunca se mergea
    sobre un sha que no sea el registrado.
    """
    pedidos = _pedidos_de_pr(root, pr)
    heads = [json.loads(receipt(root, pedido).read_text(encoding="utf-8")).get("pr_head")
             for pedido in pedidos]
    registrados = {h for h in heads if h}
    if not registrados:
        return None
    if len(registrados) != 1 or None in heads:
        raise ValueError(
            f"PR #{pr}: los pedidos registran heads distintos "
            f"({', '.join(sorted(registrados))}); repite registrar-pr")
    return registrados.pop()


def _pedido_de_pr(root: str, pr: int) -> str:
    found = _pedidos_de_pr(root, pr)
    if len(found) != 1:
        raise ValueError(f"PR #{pr}: {len(found)} entregas pendientes lo registran; usa --pedido")
    return found[0]


def registrar_sin_preview(root: str, request_id: str, pr: int | None = None,
                          pr_branch: str | None = None) -> dict:
    """PREVIEW-FUERA: the only preview record is the empty one ("sin preview").

    Observes the PR like before (outside the lock) and writes `preview=None`;
    a receipt that already holds a real preview keeps it (never overwritten).
    """
    previo = json.loads(receipt(root, request_id).read_text())
    if previo.get("preview"):
        raise ValueError(f"el pedido {request_id} ya tiene preview real; no se pisa con --sin-preview")
    observed_pr = _preview_pr(_entry(root, request_id), previo, pr, pr_branch, require_open=False)
    return proyectar_recibo(root, request_id, _esperado=previo, _cambio=(
        "el pedido cambió durante la observación del PR; repite registrar-preview; no se registra"),
        **dict(observed_pr, preview=None, preview_current=False))
