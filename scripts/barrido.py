#!/usr/bin/env python3
"""Barrido periódico del núcleo: despierta buzones y ejecuta vigilancia.

El despertar lo decide el núcleo una sola vez por buzón (`despertar.despertar`):
mismo bucle, candado por buzón, dedup de anunciados y espera ante ocupada. Así
el kick de `inbox send` y esta pasada comparten las líneas `woke` del log y no
envían dos veces. El adapter solo aporta sus pasos propios (reap, pty):
`wake.sweep` no se llama desde aquí porque volvería a despertar. Con
`inbox/.pausa` con dueño, solo se despierta a ese PM y al PO.
"""
from __future__ import annotations

import ctypes
import ctypes.util
import datetime
import json
from pathlib import Path
import os
import shutil
import signal
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import archivar
import despertar
import costo_fondo
import gestion
import harness
import inbox
import pm_sessions
import proyectos
import roles
import skill_al_dia
import vigilar
import wake_nucleo


# LINEA-CIERRE-LIMPIO punto 3: una línea open sin commits propios sobre main
# (solo sincronizaciones) más vieja que esto es un resto: nadie la reclama.
LINEA_ABANDONADA_DIAS = 3

_RESTOS_AVISO = ".barrido-restos"

# FONDO-UNICO f3: el plugin deja `<buzon>/.correo-<PM>` («hay correo en <buzón>»)
# en vez de lanzar un Python por escritura. Prefijo único, sin carpeta nueva:
# un archivo directo en el buzón no dispara el watcher del plugin (filtro *.md).
MARCA_CORREO = ".correo-"


# --- LOG-FONDO-ROTA (decision del dueno 2026-11-26): 10 MB, un solo `.1` ----
# launchd abre `relay-fondo.log` al lanzar, pero el fondo vive horas drenando
# el gate y hereda su stderr. Rotar por rename dejaria al proceso vivo
# escribiendo en el `.1`; se copia a `.1` y se trunca el vivo (mismo inode, los
# fd en append siguen cayendo en el vivo). Los tres logs sin escritor se mueven
# una sola vez a `archivo/` junto a cada uno: mover, nunca borrar.
LOG_FONDO = "relay-fondo.log"
TOPE_LOG_FONDO = 10 * 1024 * 1024
LOGS_MUERTOS = ("gate-worker.log", "post-merge.log", "agent-relay-sweep.log")
MARCA_LOGS_MUERTOS = ".logs-muertos-movidos"


def _raiz_logs(casa: str | None) -> str:
    return os.path.join(casa or os.path.expanduser("~"), "Library", "Logs")


def mover_logs_muertos(raices, *, marca_nombre=MARCA_LOGS_MUERTOS) -> list[str]:
    """Mueve una sola vez los logs sin escritor a `archivo/` junto a cada uno.

    La marca por raiz congela la mudanza: aunque un nombre reaparezca, no se
    rehace. Best-effort: un error de FS nunca tumba la pasada del fondo.
    """
    salidas = []
    for raiz in raices:
        raiz = str(raiz)
        marca = os.path.join(raiz, marca_nombre)
        if os.path.exists(marca):
            continue
        archivo = os.path.join(raiz, "archivo")
        movidos = []
        for nombre in LOGS_MUERTOS:
            origen = os.path.join(raiz, nombre)
            if not os.path.isfile(origen):
                continue
            try:
                os.makedirs(archivo, exist_ok=True)
                shutil.move(origen, os.path.join(archivo, nombre))
                movidos.append(nombre)
            except OSError:
                pass
        try:
            with open(marca, "w", encoding="utf-8") as f:
                f.write("\n".join(movidos) + "\n")
        except OSError:
            pass
        if movidos:
            salidas.append(f"logs muertos: {', '.join(movidos)} -> {archivo}")
    return salidas


def rotar_log_fondo(casa: str | None = None, *, raices_muertas=None) -> list[str]:
    """Copia el vivo a `.1` y lo trunca si supera el tope; mueve los muertos.

    Nunca rename: truncar in place conserva el inode, asi un descriptor ya
    abierto en modo append sigue escribiendo en el vivo, no en `.1`.
    """
    logs = _raiz_logs(casa)
    vivo = os.path.join(logs, LOG_FONDO)
    salidas = []
    try:
        if os.path.getsize(vivo) > TOPE_LOG_FONDO:
            shutil.copyfile(vivo, vivo + ".1")
            with open(vivo, "w", encoding="utf-8"):
                pass
            salidas.append(f"log-fondo: rotado a {LOG_FONDO}.1")
    except OSError:
        pass
    if raices_muertas is None:
        raices_muertas = [logs]
        try:
            raices_muertas += [os.path.join(g, ".sesiones")
                               for g in proyectos.gestiones(casa=casa)]
        except (Exception, SystemExit):
            pass
    salidas.extend(mover_logs_muertos(raices_muertas))
    return salidas


# --- VIGIA-MEMORIA (decision del dueno 18:4x): UNA muestra por pasada -------
# El hilo lo abre y lo cierra `gate_cola.drenar`; aqui solo vive la muestra:
# una lectura de la tabla de procesos por pasada, sin hijos (ctypes/libproc en
# Darwin, /proc en Linux) y un append al log con dedup de 60 s. Sin worker,
# sin proceso propio y sin alias expuesto en gate_cola.

MB = 1024 * 1024
VENTANA_DUP_S = 60
VIGIA_NOMBRE = "vigia.jsonl"

_LIB = None
_DARWIN = sys.platform == "darwin"


class _VInfoStat(ctypes.Structure):
    _fields_ = [("dev", ctypes.c_uint32), ("mode", ctypes.c_uint16),
                ("nlink", ctypes.c_uint16), ("ino", ctypes.c_uint64),
                ("uid", ctypes.c_uint32), ("gid", ctypes.c_uint32),
                ("atime", ctypes.c_int64), ("atimens", ctypes.c_int64),
                ("mtime", ctypes.c_int64), ("mtimens", ctypes.c_int64),
                ("ctime", ctypes.c_int64), ("ctimens", ctypes.c_int64),
                ("birthtime", ctypes.c_int64), ("birthns", ctypes.c_int64),
                ("size", ctypes.c_int64), ("blocks", ctypes.c_int64),
                ("blksize", ctypes.c_int32), ("flags", ctypes.c_uint32),
                ("gen", ctypes.c_uint32), ("rdev", ctypes.c_uint32),
                ("qspare", ctypes.c_int64 * 2)]


class _VNodeInfo(ctypes.Structure):
    _fields_ = [("stat", _VInfoStat), ("type", ctypes.c_int),
                ("pad", ctypes.c_int), ("fsid", ctypes.c_int * 2)]


class _VNodeInfoPath(ctypes.Structure):
    _fields_ = [("vi", _VNodeInfo), ("path", ctypes.c_char * 1024)]


class _VNodePathInfo(ctypes.Structure):
    _fields_ = [("cdir", _VNodeInfoPath), ("rdir", _VNodeInfoPath)]


class _BsdInfo(ctypes.Structure):
    _fields_ = [("flags", ctypes.c_uint32), ("status", ctypes.c_uint32),
                ("xstatus", ctypes.c_uint32), ("pid", ctypes.c_uint32),
                ("ppid", ctypes.c_uint32), ("uid", ctypes.c_uint32),
                ("gid", ctypes.c_uint32), ("ruid", ctypes.c_uint32),
                ("rgid", ctypes.c_uint32), ("svuid", ctypes.c_uint32),
                ("svgid", ctypes.c_uint32), ("rfu1", ctypes.c_uint32),
                ("comm", ctypes.c_char * 16), ("name", ctypes.c_char * 32),
                ("nfiles", ctypes.c_uint32), ("pgid", ctypes.c_uint32),
                ("pjobc", ctypes.c_uint32), ("tdev", ctypes.c_uint32),
                ("tpgid", ctypes.c_uint32), ("nice", ctypes.c_int32),
                ("start_sec", ctypes.c_uint64), ("start_usec", ctypes.c_uint64)]


class _Rusage0(ctypes.Structure):
    _fields_ = [("uuid", ctypes.c_uint8 * 16), ("user_time", ctypes.c_uint64),
                ("system_time", ctypes.c_uint64), ("pkg_idle", ctypes.c_uint64),
                ("intr", ctypes.c_uint64), ("pageins", ctypes.c_uint64),
                ("wired", ctypes.c_uint64), ("resident", ctypes.c_uint64),
                ("phys_footprint", ctypes.c_uint64),
                ("start_abs", ctypes.c_uint64), ("exit_abs", ctypes.c_uint64)]


def _libproc():
    global _LIB
    if _LIB is None:
        nombre = ctypes.util.find_library("proc") or "/usr/lib/libproc.dylib"
        lib = ctypes.CDLL(nombre)
        lib.proc_listpids.argtypes = [ctypes.c_uint32, ctypes.c_uint32,
                                      ctypes.c_void_p, ctypes.c_int]
        lib.proc_listpids.restype = ctypes.c_int
        lib.proc_pidinfo.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_uint64,
                                     ctypes.c_void_p, ctypes.c_int]
        lib.proc_pidinfo.restype = ctypes.c_int
        lib.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
        lib.proc_pid_rusage.restype = ctypes.c_int
        _LIB = lib
    return _LIB


def _pids_darwin() -> list[int]:
    try:
        lib = _libproc()
        tam = 40_000
        for _ in range(4):
            buf = ctypes.create_string_buffer(tam)
            n = lib.proc_listpids(1, 0, buf, tam)  # PROC_ALL_PIDS
            if n < 0:
                return []
            if n > tam:
                tam = n + 4096
                continue
            return [int.from_bytes(buf.raw[i:i + 4], "little")
                    for i in range(0, n, 4)
                    if int.from_bytes(buf.raw[i:i + 4], "little") > 0]
    except Exception:
        return []


def _fila_darwin(pid: int) -> dict | None:
    try:
        lib = _libproc()
        bsd = _BsdInfo()
        if lib.proc_pidinfo(pid, 3, 0, ctypes.byref(bsd), ctypes.sizeof(bsd)) != ctypes.sizeof(bsd):
            return None
        vn = _VNodePathInfo()
        hay_cwd = lib.proc_pidinfo(pid, 9, 0, ctypes.byref(vn), ctypes.sizeof(vn)) > 0
        # libproc entrega la ruta canonica del kernel: sin realpath por pid.
        cwd = vn.cdir.path.split(b"\x00", 1)[0].decode("utf-8", "replace") if hay_cwd else ""
        ru = _Rusage0()
        if lib.proc_pid_rusage(pid, 0, ctypes.byref(ru)) != 0:
            return None
        inicio = bsd.start_sec + bsd.start_usec / 1_000_000
        return {"pid": pid, "pgid": bsd.pgid, "ppid": bsd.ppid, "cwd": cwd,
                "huella_mb": round(ru.phys_footprint / MB, 1),
                "tiempo_s": round(max(0.0, time.time() - inicio), 1),
                "nombre": os.path.basename(
                    bsd.comm.split(b"\x00", 1)[0].decode("utf-8", "replace"))}
    except Exception:
        return None


def _pids_linux() -> list[int]:
    try:
        return [int(n) for n in os.listdir("/proc") if n.isdigit()]
    except OSError:
        return []


def _fila_linux(pid: int) -> dict | None:
    try:
        with open(f"/proc/{pid}/stat", encoding="utf-8") as f:
            est = f.read()
        comm = est.split("(", 1)[1].rsplit(")", 1)[0]
        campos = est.rsplit(")", 1)[1].split()
        ppid, pgid = int(campos[1]), int(campos[2])
        inicio = int(campos[19]) / os.sysconf("SC_CLK_TCK")
        cwd = os.readlink(f"/proc/{pid}/cwd")
        rss = 0
        with open(f"/proc/{pid}/status", encoding="utf-8") as f:
            for ln in f:
                if ln.startswith("VmRSS:"):
                    rss = int(ln.split()[1]) * 1024
                    break
        with open("/proc/uptime", encoding="utf-8") as f:
            uptime = float(f.read().split()[0])
        return {"pid": pid, "pgid": pgid, "ppid": ppid, "cwd": cwd,
                "huella_mb": round(rss / MB, 1),
                "tiempo_s": round(max(0.0, uptime - inicio), 1),
                "nombre": comm.split("\x00", 1)[0]}
    except Exception:
        return None


_pids = _pids_darwin if _DARWIN else _pids_linux
_fila = _fila_darwin if _DARWIN else _fila_linux


def _procesos() -> list[dict]:
    """Una sola lectura de la tabla: una fila por pid vivo, sin lanzar nada."""
    filas = []
    for pid in sorted(set(_pids())):
        fila = _fila(pid)
        if fila:
            filas.append(fila)
    return filas


def _grupos(filas: list[dict]) -> list[dict]:
    """Agrupa por pgid; el lider es el pid menor y la huella suma miembros."""
    agrupado: dict[int, dict] = {}
    for f in sorted(filas, key=lambda d: d["pid"]):
        g = agrupado.setdefault(f["pgid"], {
            "pgid": f["pgid"], "pid": f["pid"], "cwd": f.get("cwd", ""),
            "tiempo_s": f.get("tiempo_s", 0), "nombre": f.get("nombre", ""),
            "huella_mb": 0.0, "miembros": 0})
        g["huella_mb"] += f.get("huella_mb") or 0.0
        g["miembros"] += 1
        if not g["cwd"] and f.get("cwd"):
            g["cwd"] = f["cwd"]
    for g in agrupado.values():
        g["huella_mb"] = round(g["huella_mb"], 1)
    return list(agrupado.values())


def _dentro(path: str, top: str) -> bool:
    path = os.path.realpath(path)
    return path == top or path.startswith(top + os.sep)


def ruta_vigia(gestion: str) -> str:
    return os.path.join(gestion, ".sesiones", VIGIA_NOMBRE)


def _ya_registrado(path: str, ahora: datetime.datetime) -> bool:
    """Hay una fila de hace menos de `VENTANA_DUP_S`: no escribir de nuevo."""
    try:
        with open(path, encoding="utf-8") as f:
            lineas = [l for l in f if l.strip()]
        if not lineas:
            return False
        ts = datetime.datetime.fromisoformat(json.loads(lineas[-1])["ts"])
        return 0 <= (ahora - ts).total_seconds() < VENTANA_DUP_S
    except (OSError, ValueError, KeyError, TypeError):
        return False


def muestrear(gestion: str, *, filas=None, activos=None, matar=None, ahora=None,
              avisar=None) -> list[dict]:
    """Una pasada del vigia: corta el grupo desbocado de un pedido vivo.

    El tope es `umbrales.vigia_huella_mb` (2048) y el `cwd` del lider debe caer
    dentro del `directory` de un pedido vivo (`_active_counts`). El grupo del
    propio proceso, `serve`, el daemon pty, PM/PO y los lideres fuera de un
    worktree vivo quedan intactos. Una fila por corte en `.sesiones/vigia.jsonl`
    (append, dedup de 60 s) y un `[aviso]` al PM. Los dobles son el candado.
    """
    import inbox
    import roles
    import umbrales
    from lanzar import _active_counts

    root = os.path.join(gestion, "inbox")
    try:
        tope = float(umbrales.leer(gestion).get("vigia_huella_mb", 2048))
    except (TypeError, ValueError):
        tope = 2048.0
    ahora = ahora or datetime.datetime.now().astimezone()
    filas = _procesos() if filas is None else filas
    if activos is None:
        try:
            _, _, activos = _active_counts(root)
        except Exception:
            activos = []
    vivos = [(os.path.realpath(e["directory"]), e) for e in activos or []
             if e.get("directory") and os.path.isabs(e["directory"])]
    if matar is None:
        matar = lambda pgid, sig: os.killpg(pgid, sig)
    if avisar is None:
        avisar = lambda destino, texto: inbox.send(root, destino, "check", texto)
    excluidos = {os.getpgrp()}
    cortes = []
    for g in _grupos(filas):
        if g["huella_mb"] <= tope or g["pgid"] in excluidos or not g.get("cwd"):
            continue
        pedido = next((e for top, e in vivos if _dentro(g["cwd"], top)), None)
        if pedido is None:
            continue
        try:
            matar(g["pgid"], signal.SIGKILL)
        except Exception:
            continue
        ticket = pedido.get("ticket") or pedido.get("id") or "?"
        cortes.append({"ts": ahora.isoformat(timespec="seconds"),
                       "pgid": g["pgid"], "pid": g["pid"], "ticket": ticket,
                       "pedido": pedido.get("id"), "pm": pedido.get("pm"),
                       "huella_mb": g["huella_mb"], "tiempo_s": g["tiempo_s"],
                       "nombre": g["nombre"], "cwd": g["cwd"],
                       "miembros": g["miembros"], "accion": "killpg",
                       "senal": "SIGKILL"})
    if not cortes:
        return cortes
    path = ruta_vigia(gestion)
    if not _ya_registrado(path, ahora):
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "a", encoding="utf-8") as f:
                for fila in cortes:
                    f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        except Exception:
            pass
        for fila in cortes:
            gb = str(round(fila["huella_mb"] / 1024, 1)).replace(".", ",")
            minutos = str(round(fila["tiempo_s"] / 60)).replace(".", ",")
            texto = (f"[aviso] vigía: cortó pgid {fila['pgid']} de "
                     f"{fila['ticket']} ({gb} GB, {minutos} min, "
                     f"{fila['nombre']}, {fila['huella_mb']:g} MB, "
                     f"{fila['cwd']})")
            try:
                avisar(fila.get("pm") or roles.po(root), texto)
            except Exception:
                pass
    return cortes


def _git(project: str, *args: str) -> str | None:
    """`git -C project ...` o None si falla (best-effort: un proyecto roto no tumba el barrido)."""
    import subprocess
    done = subprocess.run(["git", "-C", project, *args], capture_output=True, text=True)
    return done.stdout.strip() if done.returncode == 0 else None


def _proyectos_con_lineas(root: str, repo: str) -> list[str]:
    """Proyectos con líneas que vigilar: el del barrido más los del buzón."""
    proyectos: set[str] = set()

    def _es_repo(candidato: str) -> str | None:
        """Candidato a repo git, solo por filesystem (sin procesos).

        Los tests unitarios del barrido corren `barrer()` con repos falsos y el
        protocolo prohibe lanzar procesos reales en ellos: `git rev-parse`
        aquí los ponía en rojo. Un checkout (o worktree) siempre trae `.git`
        como dir o archivo; sin eso no es repo y se ignora.
        """
        try:
            real = os.path.realpath(candidato)
        except (OSError, TypeError):
            return None
        if not isinstance(real, str) or not real:
            return None
        gitdir = os.path.join(real, ".git")
        if os.path.isdir(gitdir) or os.path.isfile(gitdir):
            return real
        return None

    for candidato in [repo]:
        if candidato and _es_repo(candidato):
            proyectos.add(_es_repo(candidato))
    try:
        for e in inbox.launch_records(root):
            project = (e or {}).get("project")
            real = project and _es_repo(project)
            if real:
                proyectos.add(real)
    except Exception:
        pass
    try:
        import glob
        import json
        for path in glob.glob(os.path.join(root, ".lineas", "*.json")):
            try:
                with open(path, encoding="utf-8") as f:
                    project = json.load(f).get("project")
                real = project and _es_repo(project)
                if real:
                    proyectos.add(real)
            except (OSError, ValueError):
                continue
    except Exception:
        pass
    return sorted(proyectos)


def _registros_lineas(root: str) -> dict[str, dict]:
    """Registros `.lineas/*.json` por nombre de línea (cualquier estado)."""
    import glob
    import json
    registros = {}
    try:
        rutas = glob.glob(os.path.join(root, ".lineas", "*.json"))
    except OSError:
        return registros
    for path in sorted(rutas):
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if isinstance(datos, dict) and datos.get("linea"):
            registros[datos["linea"]] = datos
    return registros


def _commits_propios(project: str, branch: str, main: str) -> list[str]:
    """Subjects propios de la rama sobre main (primera ascendencia, sin sincronizaciones)."""
    log = _git(project, "log", "--first-parent", "--format=%s", f"{main}..{branch}")
    if log is None:
        return []
    return [s for s in log.splitlines() if s and not s.startswith("Sincroniza ")]


def _dias_quieta(root: str, name: str, project: str, branch: str) -> float | None:
    """Días desde la última actividad de la línea (tip de la rama o registro)."""
    import time
    momentos = []
    tip = _git(project, "log", "-1", "--format=%ct", branch)
    if tip is not None:
        try:
            momentos.append(float(tip.splitlines()[0]))
        except (ValueError, IndexError):
            pass
    try:
        momentos.append(os.path.getmtime(os.path.join(root, ".lineas", f"{name}.json")))
    except OSError:
        pass
    return (time.time() - max(momentos)) / 86400 if momentos else None


def restos_de_lineas(root: str, repo: str) -> list[str]:
    """Restos del ciclo de líneas (LINEA-CIERRE-LIMPIO punto 3): ramas `pm/*`
    sin registro; registros closed o discarded con rama o worktree vivos;
    registros open quietos sin commits propios sobre main. Solo detecta: no
    borra nada. Cada línea trae el comando exacto para retirarla a mano.
    """
    dev_worktree = os.path.join(os.path.dirname(os.path.abspath(__file__)), "dev_worktree.py")
    registros = _registros_lineas(root)
    por_rama = {}
    for name, datos in registros.items():
        if datos.get("branch"):
            por_rama[datos["branch"]] = name
    restos = []
    for project in _proyectos_con_lineas(root, repo):
        ramas = _git(project, "branch", "--list", "--format=%(refname:short)", "pm/*")
        if ramas is None:
            continue
        vivas = {r.strip() for r in ramas.splitlines() if r.strip()}
        remotas = _git(project, "branch", "--remotes", "--list", "origin/pm/*")
        remotas_vivas = {r.strip().removeprefix("origin/") for r in (remotas or "").splitlines() if r.strip()}
        main = _git(project, "rev-parse", "--verify", "refs/heads/main")
        for branch in sorted(vivas):
            name = por_rama.get(branch)
            if name is None:
                restos.append(
                    f"rama huerfana {branch} en {project} (sin registro de linea): "
                    f"retirala con `git -C {project} branch -D {branch}` "
                    f"(si esta en un worktree, retiralo primero: `git -C {project} worktree list`)")
                continue
            datos = registros[name]
            estado = datos.get("status", "open")
            if estado in ("closed", "discarded"):
                detalle = []
                if os.path.isdir(datos.get("directory") or ""):
                    detalle.append("worktree vivo")
                if branch in remotas_vivas:
                    detalle.append("rama remota viva")
                else:
                    detalle.append("rama local viva")
                restos.append(
                    f"linea {name} ({estado}) con restos ({', '.join(detalle)}): "
                    f"completa el retiro con `python3 {dev_worktree} linea descartar "
                    f"{root} --linea {name} --motivo \"retiro de restos\"`")
            elif estado == "open" and main is not None:
                if not _commits_propios(project, branch, main):
                    quieta = _dias_quieta(root, name, project, branch)
                    if quieta is not None and quieta > LINEA_ABANDONADA_DIAS:
                        restos.append(
                            f"linea {name} (open) sin commits propios sobre main desde hace "
                            f"{quieta:.0f} dias: descartala con `python3 {dev_worktree} linea "
                            f"descartar {root} --linea {name} --motivo \"linea quieta sin commits propios\"`")
        for name, datos in sorted(registros.items()):
            if datos.get("status") != "open":
                continue
            if (datos.get("branch") or "") in vivas:
                continue
            if datos.get("project") != project and os.path.realpath(datos.get("project") or "") != project:
                continue
            if os.path.isdir(datos.get("directory") or ""):
                continue
            restos.append(
                f"linea {name} (open) sin rama ni worktree: el registro quedo a medias; "
                f"complétalo con `python3 {dev_worktree} linea descartar "
                f"{root} --linea {name} --motivo \"registro sin rama ni worktree\"`")
    return restos


def items_nuevos(vistos: dict, buzon: str, claves: list[str]) -> list[str]:
    """De `claves`, solo las que no estaban en el aviso anterior a `buzón`.

    El dedup pasa a ser por ítem: se guarda la lista actual, no una firma de la
    lista, así un ítem nuevo se nombra sin arrastrar los fijos. Si un ítem
    desaparece, deja de contar como avisado (igual que el dedup de lista).
    """
    actuales = list(dict.fromkeys(claves))
    anteriores = set(vistos.get(buzon) or ())
    nuevos = [c for c in actuales if c not in anteriores]
    vistos[buzon] = actuales
    return nuevos






_TOPE_AVISO_PR = 300  # AVISOS-CORTOS: una línea, con la URL incluida


def _gate_resumen(project: str, pr: int, head: str) -> str:
    """`gate <resultado> <corridos>/<fallidos>/<errores>` de la fila del head.

    Sin fila legible, `gate sin fila`: el aviso nunca inventa un resultado.
    """
    import gestion
    ruta = Path(gestion.raiz_gestion(project), ".sesiones", "gates.jsonl")
    try:
        filas = [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines() if l.strip()]
    except (OSError, ValueError):
        return "gate sin fila"
    nombre = os.path.basename(os.path.abspath(project))
    fila = next((f for f in reversed(filas)
                 if f.get("proyecto") == nombre and f.get("pr") == pr
                 and f.get("sha", f.get("head")) == head and isinstance(f.get("tests"), dict)), None)
    if fila is None:
        return "gate sin fila"
    t = fila["tests"]
    return (f"gate {fila.get('resultado') or '?'} "
            f"{t.get('corridos', 0)}/{t.get('fallidos', 0)}/{t.get('errores', 0)}")


def linea_aviso_pr(entry: dict, data: dict, *, firmas: list[str], reporte: Path | None,
                    decisiones: str | None, atrasada: str | None, token: str, alcance: str,
                    mirar: str | None = None, root: str | None = None) -> str:
    """El cuerpo de la línea; el `[encargo]` lo pone quien llama (AST del gate)."""
    url = f"https://github.com/{data['pr_repo']}/pull/{data['pr']}"
    head = data["pr_head"][:12]
    ticket = entry.get("ticket") or entry["id"].split("--")[0]
    partes = [f"PR #{data['pr']}", head, ticket, f"PM {entry.get('pm') or '?'}",
              _gate_resumen(entry.get("project") or "", data["pr"], data["pr_head"]),
              f"firma {'+'.join(firmas)}", alcance, f"ver reporte {reporte or '?'}", url]
    if decisiones:
        partes.append(f"{'Decisiones fuera del ticket' if mirar else 'decisiones'}: {decisiones}")
    if atrasada:
        partes.append(atrasada)
    if mirar:  # heredado: conserva las tres citas, sin tope de 300
        partes[:0] = ["PR listo para revisión:"]
        partes.append(f"Qué mirar con sesión: {mirar}")
        if root is not None:
            partes.append(f"Preview: python3 {Path(__file__).resolve()} preview {root} --pr {data['pr']}")
    partes.append(token)
    texto = " ".join(partes)
    if not mirar:
        for viejo, nuevo in ((f" {alcance}", ""),
                             (str(reporte), reporte.name) if reporte else ("\0", "\0"),
                             (f" decisiones: {decisiones}", ""), (head, head[:7])):
            if len(texto) > _TOPE_AVISO_PR:
                texto = texto.replace(viejo, nuevo, 1)
        if len(texto) > _TOPE_AVISO_PR:
            cola = f"{url} {token}"
            texto = texto[:max(0, _TOPE_AVISO_PR - len(cola) - 1)].rstrip() + " " + cola
    return texto[:_TOPE_AVISO_PR] if not mirar else texto


def _avisar_restos(root: str, repo: str) -> list[str]:
    """Avisa al PO solo de los restos de líneas nuevos desde el aviso anterior.

    El barrido corre cada 2 min: sin dedup por ítem, el mismo aviso llegaría
    cientos de veces y uno nuevo arrastraría todos los fijos. La marca guarda
    la lista anterior por buzón (`items_nuevos`), no el texto completo.
    """
    restos = restos_de_lineas(root, repo)
    marca = os.path.join(root, _RESTOS_AVISO)
    buzon = roles.po(root)
    vistos: dict = {}
    try:
        with open(marca, encoding="utf-8") as f:
            datos = json.loads(f.read())
        if isinstance(datos, dict):
            vistos = datos
    except (OSError, ValueError):
        pass
    nuevos = items_nuevos(vistos, buzon, restos)
    try:
        if restos:
            with open(marca, "w", encoding="utf-8") as f:
                json.dump(vistos, f)
        elif os.path.isfile(marca):
            os.remove(marca)
    except OSError:
        pass
    if not nuevos:
        return []
    texto = ("[aviso] restos del ciclo de lineas (no se borra solo):\n"
             + "\n".join(f"- {r}" for r in nuevos))
    inbox.send(root, buzon, "barrido", texto)
    return restos


def _sincronizar_skill(root: str) -> list[str]:
    """SKILL-SIGUE-MAIN: una sola vez por pasada, best-effort, con línea en el log.

    Sin buzón real no hay avisos que dedup ni sesiones que despertar: los
    candados con roots falsos no lanzan git (protocolo-tests M-49).
    """
    if not os.path.isdir(root):
        return []
    try:
        aviso = skill_al_dia.sincronizar(raiz_buzon=root)
    except Exception as exc:
        aviso = "falló: %s" % exc
    return [f"skill-al-dia: {aviso}"] if aviso else []


def _commitear_pendiente(repo: str) -> list[str]:
    """GESTION-COMMITEADA: una pasada deja la gestión sin cambios sin commitear.

    Best-effort: el barrido nunca se cae por un commit fallido (`commitear` ya
    dejó la línea en el log). Con un repo falso de tests no hay `.git` y no se
    lanza ningún proceso.
    """
    try:
        gr = gestion.raiz_gestion(repo)
        rutas = gestion.pendientes(gr)
    except Exception:
        return []
    if not rutas:
        return []
    sha = gestion.commitear(gr, rutas,
                            f"gestion: snapshot del barrido ({len(rutas)} rutas)")
    if sha:
        return [f"gestion: {len(rutas)} rutas commiteadas en {sha[:8]}"]
    return ["gestion: commit pendiente sin lograr (ver inbox/commitear.log)"]


def marcas_correo(root: str) -> list[str]:
    """Buzones marcados por el plugin: `os.listdir`, sin procesos (FONDO-SUB10)."""
    try:
        nombres = os.listdir(root)
    except OSError:
        return []
    return sorted(n[len(MARCA_CORREO):] for n in nombres
                  if n.startswith(MARCA_CORREO) and len(n) > len(MARCA_CORREO))


def atender_marcas_correo(root: str) -> list[str]:
    """Atiende en la vuelta barata las marcas «hay correo en <buzón>».

    Sin marca cuesta un `listdir` y 0 procesos (meta FONDO-SUB10: decidir no
    hacer nada < 10 ms). Con marca, aplica la misma regla barata que el resto
    del fondo (`despertar.debe_despertar`) antes de despertar **en este
    proceso**: sin sesión o sin no-leídos no se lanza nada. La marca se consume
    siempre, así una marca vieja no se reintenta en cada vuelta. Best-effort:
    un buzón roto no tumba la vuelta ni el drenaje del gate.
    """
    atendidas = []
    for buzon in marcas_correo(root):
        marca = os.path.join(root, MARCA_CORREO + buzon)
        try:
            if despertar.debe_despertar(root, buzon):
                despertar.despertar(root, buzon)
                atendidas.append(buzon)
        except (Exception, SystemExit):
            pass
        finally:
            try:
                os.remove(marca)
            except OSError:
                pass
    return atendidas


def verificar_harnesses(repo: str, *, correr=None, humo=None, crear=None,
                        gestion_dir=None) -> list[str]:
    """F2: humo por capacidad SOLO si cambio la version del binario.

    `correr`, `humo` y `crear` son los dobles de los candados. Nunca corre en
    el gate: la suite fija `gestion.TEST_REPO_ENV` y aqui se sale sin lanzar
    ningun proceso. El estado se escribe en `<gestion>/.sesiones/`.
    """
    if os.environ.get(gestion.TEST_REPO_ENV, "").strip():
        return []
    root = wake_nucleo.mailbox_root(repo)
    gestion_dir = gestion_dir or os.path.dirname(os.path.abspath(root))
    adapters = os.path.abspath(os.path.join(os.path.dirname(__file__), "../adapters"))
    salidas = []
    for nombre in harness.registrados(adapters):
        try:
            rc = harness.verificar_si_cambio(nombre, adapters, gestion=gestion_dir,
                                             correr=correr, humo=humo, crear=crear)
        except (OSError, ValueError, LookupError) as exc:
            salidas.append(f"{nombre}: verificacion: error ({exc})")
            continue
        if rc is not None:
            salidas.append(f"{nombre}: verificacion: {'ok' if rc == 0 else 'pendiente'}")
    return salidas


# La cadencia del check y el archivo la imponía el barrido del adapter; vive aquí
# desde que el barrido lo corre todo el núcleo (WAKE-ADAPTER-FINO P1).
BARRIDO_MARCA = ".barrido-check"
KICK_INTERVALO_S = 300


def check_y_archivar(repo: str, root: str) -> list[str]:
    """Check con `--sin-barrido` y archivo, una vez por cadencia; nunca tumba el barrido."""
    if not os.path.isdir(root):  # dobles de test y buzones mudos: sin marca ni efectos
        return []
    t0 = costo_fondo.ahora_ms()
    marca = os.path.join(root, BARRIDO_MARCA)
    try:
        if time.time() - os.path.getmtime(marca) < KICK_INTERVALO_S:
            costo_fondo.anotar("sweep", root, t0, "omitido: barrido reciente")
            return []
    except OSError:
        pass
    try:
        open(marca, "w").close()
    except OSError:
        pass
    try:
        inbox.main(["check", root, "--sin-barrido"])
    except (Exception, SystemExit) as exc:
        print(f"inbox check: {exc}", file=sys.stderr)
    salidas: list[str] = []
    try:
        for linea in archivar.archive(repo, tables=False):
            wake_nucleo.log(root, "archivo", linea)
            salidas.append(linea)
    except (Exception, SystemExit):
        costo_fondo.anotar("sweep", root, t0, "error")
        raise
    costo_fondo.anotar("sweep", root, t0, "hizo")
    marcar_barrido(repo)
    return salidas


def kick(root: str) -> list[str]:
    """Disparo desde check/lanzar: solo el líder y respetando la cadencia."""
    import barrido_lider  # perezoso: el fondo ya lo importa en su propia ruta
    if not barrido_lider.soy_lider(root):
        return ["no es líder, se omite este barrido"]
    try:
        if time.time() - os.path.getmtime(os.path.join(root, BARRIDO_MARCA)) < KICK_INTERVALO_S:
            return ["barrido reciente, se omite este"]
    except OSError:
        pass
    project = next((e.get("project") for e in inbox.launch_records(root)
                    if e.get("project") and os.path.isdir(e["project"])), None)
    if not project:
        return []
    return [f"barrido disparado: {project}"] + barrer(project)


def barrer(repo: str) -> list[str]:
    repo = wake_nucleo.repo_arg(repo)
    root = wake_nucleo.mailbox_root(repo)
    adapters = os.path.abspath(os.path.join(os.path.dirname(__file__), "../adapters"))
    registros = pm_sessions.registry(root)
    pausa = inbox.pause(root)
    permitidos = None if pausa is None else (
        {pausa["owner"], roles.po(root)} if pausa["owner"] else {roles.po(root)})

    por_harness: dict[str, list[str]] = {}
    for pm, entry in registros.items():
        if not isinstance(entry, dict) or not entry.get("id") or entry.get("creating"):
            continue
        # El núcleo no nombra ningún harness: solo enruta lo que el registro dice.
        nombre = entry.get("harness")
        if not nombre:
            continue
        por_harness.setdefault(nombre, []).append(pm)

    salidas = _sincronizar_skill(root)  # una vez por pasada, no por proyecto
    salidas.extend(verificar_harnesses(repo))
    for nombre, buzones in sorted(por_harness.items()):
        modulo = harness.cargar(adapters, nombre)
        h = modulo.crear(root)
        for pm in buzones:
            if permitidos is not None and pm not in permitidos:
                continue
            if not any(m.unread for m in inbox.messages(root, pm)):
                continue
            _rc, linea = despertar.despertar(root, pm)
            if linea is not None:
                salidas.append(linea)
        propios = getattr(modulo, "propios_barrido", lambda _repo: ())(repo)
        vigilar.ciclo(h, root, propios=propios)
    # FONDO-UNICO f3: las marcas del plugin se atienden aquí, en la misma
    # vuelta barata, sin lanzar Python por cada escritura de buzón.
    atendidas = atender_marcas_correo(root)
    if atendidas:
        salidas.append("correo: " + ", ".join(atendidas))
    salidas.extend(f"restos: {r}" for r in _avisar_restos(root, repo))
    # GESTION-COMMITEADA: al final de la pasada, después de todos los escritos.
    salidas.extend(_commitear_pendiente(repo))
    salidas.extend(check_y_archivar(repo, root))
    return salidas


def marcar_barrido(repo: str, casa: str | None = None) -> None:
    """Esta pasada barrió el proyecto: cuenta para el candado sin-barrido.

    Best-effort: un error al escribir el estado nunca tumba el barrido.
    """
    try:
        turno = proyectos.turno_actual(casa)
        proyectos.marcar(repo, turno=max(turno, 0), casa=casa)
    except Exception:
        pass


def _pasada_barrido_fondo(casa: str | None) -> list[str]:
    """Fase 1 del fondo: barrer y despertar cada proyecto registrado.

    Separada de `barrer_fondo` para que el hilo principal pueda repetirla
    mientras el gate drena en el suyo. Cada pasada anota su turno: una
    repetición equivale a la vuelta que launchd no llega a lanzar porque el
    proceso sigue vivo drenando.
    """
    turno = proyectos.avanzar_turno(casa=casa)
    salidas = []
    registrados = proyectos.lista(casa=casa)
    if not registrados:
        return [f"vuelta {turno}: sin proyectos registrados"]
    # STATUS-SINCRONIZADO: el fondo es el único escritor del estado derivado.
    # Una gestión por vuelta, antes de barrer buzones; un fallo se informa aquí
    # mismo y no tumba ni el barrido ni el gate.
    import status
    for gr in proyectos.gestiones(casa=casa):
        try:
            status.sincronizar(gr)
        except (Exception, SystemExit) as exc:
            salidas.append(f"{gr}: sincronizar: error ({exc})")
        # PULSO-TOKENS: una muestra de PO/PM por gestión, con dedup de 10 min
        # dentro del propio muestreador. Best-effort: un lector que falla no
        # tumba la fase 1 ni el drenaje del gate.
        try:
            import observa_devs
            filas = observa_devs.muestrear_tokens(gr)
            if filas:
                salidas.append(f"tokens: {len(filas)} filas en {gr}")
        except (Exception, SystemExit) as exc:
            salidas.append(f"{gr}: tokens: error ({exc})")
    for entry in registrados:
        repo = entry.get("repo", "")
        if not repo or not os.path.isdir(os.path.join(repo, ".git")):
            salidas.append(f"{repo or '?'}: sin repo, se salta")
            continue
        t0 = costo_fondo.ahora_ms()
        try:
            hechos = barrer(repo)
        except (Exception, SystemExit) as exc:
            try:
                costo_fondo.anotar("sweep", wake_nucleo.mailbox_root(repo),
                                   t0, "error")
            except (Exception, SystemExit):
                pass
            salidas.append(f"{repo}: error ({exc})")
            continue
        proyectos.marcar(repo, turno=turno, casa=casa)
        try:
            costo_fondo.anotar("sweep", wake_nucleo.mailbox_root(repo),
                               t0, "hizo")
        except (Exception, SystemExit):
            pass
        salidas.append(f"{repo}: " + ("; ".join(hechos) if hechos else "sin novedades"))
    return salidas


def barrer_fondo(casa: str | None = None) -> list[str]:
    """Una vuelta del job único: barre, drena el gate y no frena los despertares.

    Por proyecto decide barato (lo mismo que `barrer`: solo despierta
    buzones con no-leídos) y anota la vuelta que lo barrió (candado
    «sin barrido en N vueltas»). M-204: registra `hizo` por proyecto en
    `costo-fondo.jsonl` (best-effort, nunca tumba la vuelta). Fase 3: en la
    misma pasada atiende las marcas `.correo-<PM>` del plugin, sin Python por
    escritura de buzón. Sin liderazgo de máquina, sale sin barrer dos veces
    (dos jobs a la vez).

    Fase 2 (GATE-SIN-FRENAR-WAKES): el drenaje corre en un hilo del mismo
    proceso, con el mismo mecanismo `threading` que el vigía de VIGIA-MEMORIA
    (`gate_cola.drenar` ya abre su hilo): sin segundo job, sin otro proceso y
    sin tocar `gate_cola`. Mientras ese hilo vive, el hilo principal repite la
    fase 1 cada `StartInterval` (`umbrales.barrido_intervalo_s`, 120 s) para
    que un correo escrito durante una suite despierte antes de que la suite
    termine. Al terminar el drenaje la vuelta sale como hoy. Nada cambia en el
    gate: mismo tope `gate_concurrencia`, misma cola, mismas filas. Cada lado
    es best-effort: una excepción en el gate no tumba los despertares y una
    excepción en el barrido no tumba el gate.
    """
    import barrido_lider
    if not barrido_lider.soy_lider_fondo():
        return ["no es líder del fondo, se omite esta vuelta"]
    # LOG-FONDO-ROTA: al inicio de la pasada, antes de que esta escriba nada.
    # La suite fija HOME temporal y SCRUM_TEST_REPO: nunca toca el log real.
    if not os.environ.get(gestion.TEST_REPO_ENV, "").strip():
        rotar_log_fondo(casa)
    if not proyectos.lista(casa=casa):
        turno = proyectos.avanzar_turno(casa=casa)
        return [f"vuelta {turno}: sin proyectos registrados"]

    salidas = []
    try:
        salidas.extend(_pasada_barrido_fondo(casa))
    except (Exception, SystemExit) as exc:
        salidas.append(f"fase 1: error ({exc})")

    # El drenaje corre en un hilo del mismo proceso: `gate_cola.drenar` sigue
    # siendo el único drenador (mismo tope global, una gestión detrás de otra).
    # Sin worker propio: un solo job de fondo, como exige FONDO-UNICO.
    import gate_cola
    import threading
    import umbrales
    estado: dict = {"drenados": [], "error": None}

    def _drenar():
        try:
            estado["drenados"] = gate_cola.drenar(proyectos.gestiones(casa=casa))
        except (Exception, SystemExit) as exc:
            estado["error"] = str(exc)

    hilo = threading.Thread(target=_drenar, name="gate-fondo", daemon=True)
    hilo.start()
    intervalo = umbrales.barrido_intervalo_s
    while hilo.is_alive():
        hilo.join(intervalo)
        if hilo.is_alive():
            try:
                salidas.extend(_pasada_barrido_fondo(casa))
            except (Exception, SystemExit) as exc:
                salidas.append(f"fase 1: error ({exc})")
    if estado["error"] is not None:
        salidas.append(f"gate: error ({estado['error']})")
    salidas.append(f"gate: {len(estado['drenados'])} drenados")
    return salidas


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if argv == ["--fondo"]:
        print("\n".join(barrer_fondo()) or "sin proyectos registrados")
        return 0
    if len(argv) == 2 and argv[0] == "--kick":
        print("\n".join(kick(argv[1])))
        return 0
    if not argv or any(a.startswith("-") for a in argv):
        print("uso: barrido.py [--fondo | --kick <buzon> | <repo> ...]", file=sys.stderr)
        return 2
    # Un plist por máquina con lista de repos (BARRIDO-MAQUINA): en serie.
    for repo in argv:
        print("\n".join(barrer(repo)) or "sin buzones con mensajes sin leer")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

# Guard del reap incremental. Vive aqui y no en wake.py porque el puerto
# opencode carga su propia instancia de wake.py: las dos comparten este modulo
# (importado por nombre), así que la restricción de lectura llega al
# `find_all_sessions` que usa `h.sesiones()` en producción.
CANDIDATAS_REAP: dict = {}


def avisar_reap_lento(root, duracion_s, umbral_s, buzon=None, send=None):
    """Avisa al PO si la pasada tardo mas del umbral; sino no escribe nada.

    `send(root, roles.po(root), "barrido", texto)` es el unico efecto. Retorna el texto
    del aviso, o None cuando la pasada esta dentro del umbral.
    """
    if duracion_s <= umbral_s:
        return None
    destino = buzon or root
    texto = (f"[bloqueo] reap de {destino} tardo {duracion_s:.0f} s "
             f"(umbral {umbral_s:g} s): la maquina quedo al 100% de CPU. "
             f"Revisa <gestion>/.sesiones/reap.jsonl antes de bajar el intervalo a 60 s.")
    (send or inbox.send)(root, roles.po(root), "barrido", texto)
    return texto
