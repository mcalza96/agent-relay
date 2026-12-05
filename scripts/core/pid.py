"""Liveness of PIDs: a zombie is NOT alive (PID-ZOMBIE).

RUST-51 bridge: the kill + `ps` syscalls stay here (effects); the rule
lives in `relay motor` (`pid.clasificar`). `ps` state starting with `Z`
reads as dead, EPERM as alive, no `ps` output as alive. Same API.
"""
import os
import subprocess

from core import rust_puente as _puente


def _evidencia(pid: int):
    """`(kill, estado)`: the evidence the motor decides over, nothing more."""
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return "ausente", None
    except PermissionError:
        return "permiso", None
    try:
        estado = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)],
                                capture_output=True, text=True, timeout=5).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return "ok", None
    return "ok", estado


def pid_vivo(pid: int) -> bool:
    """False if missing or zombie; EPERM counts as alive."""
    if pid == os.getpid():
        return True
    if not isinstance(pid, int) or pid <= 0:
        return False
    kill, estado = _evidencia(pid)
    return bool(_puente.llamar(
        "motor", {"op": "pid.clasificar", "pid": pid, "kill": kill, "estado": estado},
    )["viva"])
