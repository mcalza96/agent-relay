"""Arbol de procesos del puerto (IDENTIDAD-POR-ANCESTRO).

Sin dependencias del resto del puerto: `harness.py` reexporta estas tres
funciones para no crecer (esta en su tope de 1000 lineas). `correr` y
`tabla` son dobles para los candados; ninguna funcion nombra un harness.
"""
import os
import subprocess


def _tabla_procesos(correr=None):
    """{pid: (ppid, comando)} con `ps`; `correr` es doble para los candados."""
    if correr is None:
        r = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,command="],
                           capture_output=True, text=True)
        lineas = (r.stdout or "").splitlines()
    else:
        lineas = correr()
    tabla = {}
    for ln in lineas or []:
        partes = ln.split(None, 2)
        if len(partes) != 3:
            continue
        try:
            pid, ppid = int(partes[0]), int(partes[1])
        except ValueError:
            continue
        tabla[pid] = (ppid, partes[2])
    return tabla


def _base_ejecutable(comando):
    """Base del ejecutable del comando (sin ruta, caja ni `.exe`), en minusculas."""
    trozos = (comando or "").split()
    if not trozos:
        return ""
    base = trozos[0].replace("\\", "/").rsplit("/", 1)[-1].lower()
    if base.endswith(".exe"):
        base = base[:-4]
    return base


def proceso_por_ejecutable(ejecutables, tabla=None, yo=None, correr=None):
    """Pid del ejecutable que corre al llamador, o None; sube por los ancestros.
    `tabla` y `yo` son dobles para candados; con `ps` roto falla cerrado. El
    puerto no nombra ejecutables: los recibe como dato.
    """
    propios = frozenset(ejecutables or ())
    if yo is None:
        yo = os.getpid()
    if tabla is None:
        try:
            tabla = _tabla_procesos(correr=correr)
        except Exception:
            return None
    elif isinstance(tabla, (list, tuple)):
        tabla = _tabla_procesos(correr=lambda: tabla)
    pid = yo
    vistos = set()
    while isinstance(pid, int) and not isinstance(pid, bool) and pid > 1 \
            and pid not in vistos:
        vistos.add(pid)
        try:
            entrada = tabla.get(pid)
        except AttributeError:
            return None
        if not isinstance(entrada, (list, tuple)) or len(entrada) != 2:
            return None
        ppid, comando = entrada
        if _base_ejecutable(comando) in propios:
            return pid
        if isinstance(ppid, bool) or not isinstance(ppid, int) \
                or ppid <= 1 or ppid == pid:
            return None
        pid = ppid
    return None
