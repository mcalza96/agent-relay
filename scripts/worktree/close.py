"""Close, rebase and discard requests.

Thin bridge: closing and discarding a delivery are native
(`relay dev_worktree cerrar|descartar`); this module only forwards to the
binary and back. `--detener` still interrupts the dev through the Python
harness port first. Everything else (merge, rebase, read-only close) moved
to the native router.
"""
from __future__ import annotations

from core import rust_puente
import json
import subprocess
import sys
from worktree.state import _detener, _entry


def _nativo(accion: str, root: str, *args: str) -> dict:
    """Runs `relay dev_worktree <accion> root … --completo`: the full receipt back, the
    error text without the CLI's «No retires manualmente» line."""
    r = subprocess.run([str(rust_puente._binario()), "dev_worktree", accion, str(root), *args,
                        "--completo"], capture_output=True, text=True)
    if r.returncode:
        raise ValueError(r.stderr.removeprefix("error: ").split("\nNo retires manualmente")[0].strip())
    print(r.stderr, end="", file=sys.stderr)
    return json.loads(r.stdout)


def close(root: str, request_id: str, integrated_sha: str, db_path: str = "", synchronize: bool = False) -> dict:
    """The close is native (`relay dev_worktree cerrar --pedido`); the full receipt back."""
    return _nativo("cerrar", root, "--pedido", request_id, "--integrado", integrated_sha,
                   *(["--sincronizar"] if synchronize else []))


def descartar(root: str, request_id: str, motivo: str, db_path: str = "", detener: bool = False) -> dict:
    """`relay dev_worktree descartar` is native. `--detener` first interrupts
    the dev's turn through the Python harness port."""
    if detener:
        try:
            entry = _entry(root, request_id)
        except ValueError:
            entry = None  # never launched: nothing to interrupt
        if entry is not None:
            _detener(root, entry)
    return _nativo("descartar", root, "--pedido", request_id, "--motivo", motivo)
