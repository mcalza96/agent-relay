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


def script_en(comando, top) -> bool:
    """¿El script del comando corre código dentro de `top`?

    Solo cuentan el primer token o el primer token no opción que le sigue: un
    worktree que aparece como argumento posterior (por ejemplo un `entregar`)
    no significa que ese código esté corriendo.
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
    for trozo in candidatos:
        if not os.path.isabs(trozo):
            continue
        real = os.path.realpath(trozo)
        if real == raiz or real.startswith(raiz + os.sep):
            return True
    return False


def identidad(pid, *, correr=None):
    """`ps -p PID -o lstart=,command=` con LC_ALL=C; None si el pid no está."""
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
