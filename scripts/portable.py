"""Primitivas portables de plataforma (EJEC-P1, plan piloto 0B).

Chokepoint: todo lo Unix-only de la línea pm/ejecutable vive en las ramas
de este módulo. El resto del código llama a estas funciones y nunca importa
`fcntl` ni invoca `lsof`/`ps`/`os.kill` directamente.

- Bloqueo de archivos: `fcntl.flock` en POSIX, `msvcrt.locking` en Windows.
- PID vivo / terminar: `os.kill` con SIGTERM en POSIX, `OpenProcess` /
  `TerminateProcess` por ctypes en Windows.
- Puertos: `socket` puro (portable en ambas plataformas).
- Procesos como cwd (`lsof`) y tabla `ps`: solo existen en POSIX; acá hay
  un único punto que convierte "herramienta ausente" en `ValueError` con
  mensaje de plataforma, en vez de dejar escapar `FileNotFoundError`.

Solo stdlib, importable en Windows (ningún `import fcntl` a nivel módulo).
"""
from __future__ import annotations

import ctypes
import os
import platform
import shutil
import signal
import socket
import subprocess
import time

try:
    import fcntl
except ImportError:  # Windows: no existe; se usa msvcrt
    fcntl = None  # type: ignore

if fcntl is None:
    try:
        import msvcrt
    except ImportError:
        msvcrt = None  # type: ignore
else:
    msvcrt = None  # type: ignore

ES_WINDOWS = os.name == "nt"

# El loop bloqueante de Windows sondea cada tanto; `msvcrt.locking` con LK_LOCK
# reintenta solo 10 veces (~1 s entre cada una) y se rinde con OSError.
_MSVCRT_REINTENTO_SEG = 0.05


# --- bloqueo de archivos -------------------------------------------------

def lock_exclusive(f) -> None:
    """Candado exclusivo bloqueante (equivale a LOCK_EX). Se libera al cerrar."""
    if fcntl is not None:
        fcntl.flock(f, fcntl.LOCK_EX)
    elif msvcrt is not None:
        _msvcrt_bloqueante(f)
    else:  # pragma: no cover - no hay plataforma sin fcntl ni msvcrt
        raise OSError("bloqueo de archivos no disponible en esta plataforma")


def lock_shared(f) -> None:
    """Candado compartido bloqueante (equivale a LOCK_SH). Se libera al cerrar.

    En Windows se usa LK_RLCK, que la CRT documenta como "de lectura" pero en
    la práctica es EXCLUSIVO sobre la misma región: dos procesos no lo toman a
    la vez. El caso de lectores concurrentes (test_compartido_admite_lectores)
    solo cubre POSIX (fcntl); en Windows ese test no aplica.
    """
    if fcntl is not None:
        fcntl.flock(f, fcntl.LOCK_SH)
    elif msvcrt is not None:
        _msvcrt_bloqueante(f)
    else:  # pragma: no cover - no hay plataforma sin fcntl ni msvcrt
        raise OSError("bloqueo de archivos no disponible en esta plataforma")


def try_lock_exclusive(f) -> bool:
    """Candado exclusivo sin espera: True si quedó tomado, False si otro lo tiene."""
    if fcntl is not None:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False
        return True
    if msvcrt is not None:
        try:
            _msvcrt_lock(f, msvcrt.LK_NBLCK)
        except OSError:
            return False
        return True
    raise OSError("bloqueo de archivos no disponible en esta plataforma")  # pragma: no cover


def unlock(f) -> None:
    """Suelta el candado tomado con las funciones de arriba."""
    if fcntl is not None:
        fcntl.flock(f, fcntl.LOCK_UN)
    elif msvcrt is not None:
        pos = f.tell()
        try:
            f.seek(0)
            msvcrt.locking(f.fileno(), msvcrt.LK_UNLCK, 1)
        finally:
            f.seek(pos)
    else:  # pragma: no cover - no hay plataforma sin fcntl ni msvcrt
        raise OSError("bloqueo de archivos no disponible en esta plataforma")


def _msvcrt_lock(f, mode) -> None:
    """Un intento de candado sobre 1 byte al inicio: token mutuo, no espera."""
    pos = f.tell()
    try:
        f.seek(0)
        msvcrt.locking(f.fileno(), mode, 1)
    finally:
        f.seek(pos)


def _msvcrt_bloqueante(f) -> None:
    """Loop sobre LK_NBLCK hasta tomar el candado (no se rinde).

    `msvcrt.locking` con LK_LOCK reintenta 10 veces y levanta OSError: un
    candado retenido más de ~10 s se perdía y el llamador seguía sin candado
    (eso le pasaba a despertar_nucleo). El loop sondea con LK_NBLCK hasta
    tomarlo; ver test_bloqueo_windows_espera_retenido_mas_de_10s_simulado.
    """
    pos = f.tell()
    try:
        f.seek(0)
        while True:
            try:
                msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)
                return
            except OSError:
                time.sleep(_MSVCRT_REINTENTO_SEG)
    finally:
        f.seek(pos)


# --- PID vivo / terminar ---------------------------------------------------

def pid_alive(pid: int) -> bool:
    """True si el PID existe (sin enviarle nada observable)."""
    if not isinstance(pid, int) or isinstance(pid, bool) or pid <= 0:
        return False
    if not ES_WINDOWS:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return False
        except PermissionError:
            return True
        return True
    try:
        kernel32 = ctypes.windll.kernel32
        handle = kernel32.OpenProcess(0x1000, False, pid)  # QUERY_LIMITED_INFORMATION
        if not handle:
            return False
        kernel32.CloseHandle(handle)
        return True
    except (OSError, AttributeError, ValueError):
        return False


def terminate(pid: int) -> None:
    """Pide término al proceso (SIGTERM en POSIX, TerminateProcess en Windows).

    No espera ni escala: igual que antes, el llamador verifica después.
    """
    if not isinstance(pid, int) or isinstance(pid, bool) or pid <= 0:
        raise ValueError("PID inválido")
    if not ES_WINDOWS:
        os.kill(pid, signal.SIGTERM)
        return
    kernel32 = ctypes.windll.kernel32
    handle = kernel32.OpenProcess(0x0001, False, pid)  # PROCESS_TERMINATE
    if not handle:
        raise OSError(f"no se pudo abrir el proceso {pid}")
    try:
        if not kernel32.TerminateProcess(handle, 1):
            raise OSError(f"no se pudo terminar el proceso {pid}")
    finally:
        kernel32.CloseHandle(handle)


# --- puertos y observación de procesos --------------------------------------

def port_open(port: int, host: str = "127.0.0.1") -> bool:
    """True si algo acepta TCP en (host, port). Puro socket: portable."""
    if not isinstance(port, int) or isinstance(port, bool) or not 1 <= port <= 65535:
        raise ValueError("puerto inválido")
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.settimeout(2)
        return s.connect_ex((host, port)) == 0


def have_tool(name: str) -> bool:
    """True si el ejecutable externo está en PATH (lsof/ps solo existen en POSIX)."""
    return shutil.which(name) is not None


def run_observe(*args: str, timeout: float | None = None) -> str:
    """Ejecuta una herramienta de observación (lsof/ps) con LC_ALL=C.

    Levanta ValueError —igual que los llamadores esperan— si la herramienta
    no existe en la plataforma (Windows), si agota la espera o si su salida
    es distinta de 0/1, en vez de FileNotFoundError/TimeoutExpired crudos.
    """
    try:
        r = subprocess.run(args, capture_output=True, text=True, timeout=timeout,
                           env=dict(os.environ, LC_ALL="C"))
    except FileNotFoundError as exc:
        raise ValueError(f"no se pudo observar {args[0]}: ausente en {platform.system()}") from exc
    except subprocess.TimeoutExpired as exc:
        raise ValueError(f"no se pudo observar {args[0]}: agotó espera de {timeout}s") from exc
    if r.returncode not in (0, 1):
        raise ValueError(f"no se pudo observar {args[0]}: {r.stderr.strip()}")
    return r.stdout.strip()
