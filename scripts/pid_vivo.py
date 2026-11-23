"""Prueba de vida de PIDs con una sola regla: un zombie NO está vivo (PID-ZOMBIE).

`os.kill(pid, 0)` tiene éxito con un zombie (sigue en la tabla hasta que su
padre lo recoge) y retenía cupos/candados de entregas terminadas 11-17 min.
`ps -o stat= -p <pid>` empieza con `Z`: medido en Darwin 2026-11-23 con un
hijo de `os.fork()` + `os._exit(0)` sin `wait` (kill 0 → 0, ps → `Z`).
EPERM cuenta como vivo; sin `ps` se asume vivo (fail-safe).
"""
import os
import subprocess


def pid_vivo(pid: int) -> bool:
    """False si no existe o es zombie; EPERM cuenta como vivo."""
    if pid == os.getpid():
        return True
    if not isinstance(pid, int) or pid <= 0:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    try:
        estado = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)],
                                capture_output=True, text=True, timeout=5).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return True  # sin ps no declaramos muerto a nadie
    return not estado.startswith("Z")
