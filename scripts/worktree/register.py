"""Preview record and PR-head readers; registration itself is native (`relay dev_worktree registrar-pr`)."""
from __future__ import annotations

import json
from worktree.pr_boundary import _exigir_frontera  # noqa: F401  re-export: el módulo de cierre lo importa de aquí
from worktree.state import _entry, git, receipt  # noqa: F401  `git`: los tests lo parchean aquí
from core.records import pedidos_de_pr  # CORTE-CAPAS-MAILBOX: capa 0



def _preview_pr(entry, data, pr, pr_branch=None, *, require_open=True):
    """Vigencia del registro al mergear: la PR registrada sigue abierta con el head revisado.

    Registrar (relevo, PR vieja cerrada, entrega contenida) es nativo:
    `relay dev_worktree registrar-pr` (crates/relay-request/src/register_pr).
    """
    import worktree.pr_watch as pr_watch
    if "pr" not in data:
        raise ValueError("el PM debe registrar-pr antes del preview")
    number = data["pr"] if pr is None else pr
    if any(data.get(key) != entry.get(key) for key in
           ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega no corresponde al lanzamiento")
    if data.get("status") != "delivered":
        raise ValueError("solo una entrega pendiente admite registrar PR o preview")
    if data["pr"] != number:
        raise ValueError(f"el PR #{number} no es el registrado (#{data['pr']}); repite registrar-pr")
    observed = pr_watch.pull_identity(entry["project"], number, require_open=True)
    if data.get("pr_repo", observed["pr_repo"]).lower() != observed["pr_repo"].lower():
        raise ValueError("ya existe otro repositorio registrado; no se sobrescribe")
    git(entry["project"], "check-ref-format", "--branch", observed["pr_branch"])
    if pr_branch is not None and pr_branch != observed["pr_branch"]:
        raise ValueError("la rama indicada no corresponde al PR real")
    if data.get("reubicando"):
        raise ValueError("reubicación en curso; termina con reubicar --continuar o --abortar")
    if data.get("pr_head") != observed["pr_head"]:
        raise ValueError("el head del PR cambió o falta; el PM debe registrar-pr tras revisarlo")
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


def registrar_sin_preview(root: str, request_id: str, pr: int | None = None) -> dict:
    """PREVIEW-FUERA: `relay dev_worktree registrar-preview` is native (RUST-66 paso 2a)."""
    import subprocess
    from core import rust_puente
    r = subprocess.run([str(rust_puente._binario()), "dev_worktree", "registrar-preview", str(root),
                        "--pedido", request_id, *(["--pr", str(pr)] if pr is not None else []), "--completo"],
                       capture_output=True, text=True)
    if r.returncode:
        raise ValueError(r.stderr.removeprefix("error: ").strip())
    return json.loads(r.stdout)
