"""RUST-66 2b-3: `relay dev_worktree aprobar` is native. The Python side that
remains is the merge queue, so worker tests sign the way the binary does:
one row of the role on the exact head, then `merge_si_cumple`.
The signature decisions themselves are tested in relay-engine/tests/aprobar.rs."""
import json
from pathlib import Path


def firmar(root, gestion, pr, sha, por, candados_ok=None):
    from worktree import approvals
    from worktree.register import _pedidos_de_pr
    if (candados_ok or "").strip():
        for pedido in _pedidos_de_pr(str(root), pr):
            approvals._registrar_candados_ok(str(root), pedido, candados_ok, sha=sha)
    fila = {"pr": pr, "sha": sha, "por": por}
    ruta = Path(gestion) / ".sesiones" / "aprobaciones.jsonl"
    ruta.parent.mkdir(parents=True, exist_ok=True)
    with ruta.open("a", encoding="utf-8") as f:
        f.write(json.dumps(fila) + "\n")
    merge = approvals.merge_si_cumple(str(root), pr, sha)
    if merge is not None:
        fila["merge_auto"] = merge
    return fila
