"""Port process tree (IDENTIDAD-POR-ANCESTRO).

RUST-51 bridge: the `ps` calls stay here (effects), every rule lives in
`relay motor` (`procesos.*` ops). Same API. No function names a harness.
"""
import os
import subprocess

from core import rust_puente as _puente


def _tabla_procesos(correr=None):
    """{pid: (ppid, comando)} from `ps`; `correr` is a double for the locks."""
    if correr is None:
        r = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,command="],
                           capture_output=True, text=True)
        lineas = (r.stdout or "").splitlines()
    else:
        lineas = correr()
    texto = "\n".join(lineas or [])
    cruda = _puente.llamar("motor", {"op": "procesos.parsear_tabla", "texto": texto})["tabla"]
    return {int(pid): (ppid_cmd[0], ppid_cmd[1]) for pid, ppid_cmd in cruda.items()}


def script_en(comando, top) -> bool:
    """Does the command run code inside `top`?

    Only the first token or the first non-option token after it counts: a
    worktree showing up as a later argument (for example an `entregar`)
    does not mean that code is running.
    """
    trozos = (comando or "").split()
    if not trozos:
        return False
    candidatos = [trozos[0]]
    for trozo in trozos[1:]:
        if not trozo.startswith("-"):
            candidatos.append(trozo)
            break
    raiz = os.path.realpath(top) if top else ""
    reales = {t: os.path.realpath(t) for t in candidatos if os.path.isabs(t)}
    return bool(_puente.llamar(
        "motor", {"op": "procesos.script_en", "comando": comando,
                  "top": raiz, "reales": reales},
    )["dentro"])


def identidad(pid, *, correr=None):
    """`ps -p PID -o lstart=,command=` with LC_ALL=C; None when pid is gone."""
    ejecutar = subprocess.run if correr is None else correr
    try:
        r = ejecutar(["ps", "-p", str(pid), "-o", "lstart=,command="],
                     capture_output=True, text=True,
                     env=dict(os.environ, LC_ALL="C"))
    except Exception:
        return None
    if getattr(r, "returncode", 0):
        return None
    texto = (getattr(r, "stdout", "") or "").strip()
    return texto or None


def _base_ejecutable(comando):
    """Base of the command executable (no path, case or `.exe`), lowercase."""
    return _puente.llamar("motor", {"op": "procesos.base", "comando": comando or ""})["base"]


def proceso_por_ejecutable(ejecutables, tabla=None, yo=None, correr=None):
    """Pid of the executable running the caller, or None; climbs ancestors.
    `tabla` and `yo` are doubles for locks; with broken `ps` it fails closed.
    The port names no executables: it takes them as data.
    """
    propios = frozenset(ejecutables or ())
    if yo is None:
        yo = os.getpid()
    if tabla is None:
        try:
            tabla = _tabla_procesos(correr=correr)
        except Exception:
            return None
    if isinstance(tabla, (list, tuple)):
        vista = list(tabla)
    else:
        try:
            vista = {str(pid): list(entrada) for pid, entrada in tabla.items()}
        except (AttributeError, TypeError, ValueError):
            return None
    return _puente.llamar(
        "motor", {"op": "procesos.por_ejecutable", "ejecutables": sorted(propios),
                  "tabla": vista, "yo": yo},
    )["pid"]
