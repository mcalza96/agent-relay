#!/usr/bin/env python3
"""Barrido periódico del núcleo: vigilancia, archivo y check.

No despierta buzones: el despertar lo lanza `inbox.send` en su propio proceso
(DESPERTAR-POR-EVENTO, `despertar.esperar_y_despertar`). El adapter solo aporta
sus pasos propios (reap, pty).

RUST-50: las decisiones del fondo (arriendos en `core.consumer`, arriendo del
tick en `launcher.deadline_tick`, reloj sin reposo en `core.reposo` y
`messaging.reposo_macos`, formato de avisos en `core.sweep_primitives`)
viven en `relay motor`; este barrido las llama por los puentes y convive con
el daemon hasta que RUST-53A lo retire de launchd.
"""
from __future__ import annotations

from core import main as refmain
import ctypes
import ctypes.util
import contextlib
import datetime
import json
from pathlib import Path
import os
import signal
import sys
import time

from core import paths as _paths  # rutas del repo: sin __file__ propio tras el movimiento
from core import sweep_primitives as _fondo  # CORTE-CAPAS-FONDO R3: primitivas bajas (capa 0)
from core import reposo  # RELOJ-SIN-REPOSO: la única medida de tiempo despierto
from messaging import reposo_macos  # RELOJ-SIN-REPOSO R3: adaptador del sistema, fuera del núcleo
from core.lecturas import items_nuevos  # CORTE-CAPAS-MAILBOX: capa 0 (alias exigido por candado)
from sweep import lineas_vivas  # RELOJ-SIN-REPOSO R7/R9: línea viva, clave y dedup

sys.path.insert(0, str(_paths.SCRIPTS))
from sweep import foco  # FOCO-COHERENTE R2: el juez vive en su propio módulo
import board.archive as archivar
import core.consumer as consumidor
import launcher.background_cost as costo_fondo
import core.config as gestion
import harness
import messaging.mailbox as inbox
import worktree.engine as motor
import messaging.routing as ruteo
import wakeup.sessions as pm_sessions
import core.projects as proyectos
import core.roles as roles
import wakeup.fresh_service as servicio_fresco
import sweep.skill_sync as skill_al_dia
import core.thresholds as umbrales
import sweep.watch as vigilar
import wakeup.wake_loop as wake_nucleo
from worktree import batch as _lote  # LOTE-CHICOS: una línea en la pasada, sin reloj nuevo

# URGENTE-FONDO: `barrido --fondo` (launchd) y `barrido --kick` (Popen desde check/lanzar) son del
# sistema, no de una sesión; los devs ya los niega `consumidor.negar_desde_dev`.
SIN_REGISTRO = True

# FOCO-COHERENTE R2: compatibilidad con los candados que invocaban el juez aquí.
foco_coherente = foco.foco_coherente
FOCO_HUELLA = foco.FOCO_HUELLA


# LINEA-CIERRE-LIMPIO punto 3: una línea open sin commits propios sobre main
# (solo sincronizaciones) más vieja que esto es un resto: nadie la reclama.
LINEA_ABANDONADA_DIAS = 3

_RESTOS_AVISO = ".barrido-restos"
_CHECKOUT_AVISO = ".barrido-checkout"  # CHECKOUT-TRABADO-AVISA: marca propia del aviso de checkout trabado

# --- VIGIA-MEMORIA (decision del dueno 18:4x): UNA muestra por pasada -------
# El hilo lo abre y lo cierra `gate_cola.drenar`; aqui solo vive la muestra:
# una lectura de la tabla de procesos por pasada, sin hijos (ctypes/libproc en
# Darwin, /proc en Linux) y un append al log con dedup de 60 s. Sin worker,
# sin proceso propio y sin alias expuesto en gate_cola.

MB = 1024 * 1024
VENTANA_DUP_S = 60
VIGIA_NOMBRE = _fondo.VIGIA_NOMBRE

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
    return _fondo.ruta_vigia(gestion)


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
    """Una pasada del vigia: corta el grupo desbocado de un pedido vivo si pasa
    `umbrales.vigia_huella_mb` y su cwd está en un worktree vivo. Intactos: el
    propio proceso, `serve`, el pty, PM/PO y lideres fuera de worktree. Anota en
    `vigia.jsonl` (dedup 60 s) y avisa al PM."""
    import messaging.mailbox as inbox
    import core.roles as roles
    import core.thresholds as umbrales
    import wakeup.wake_loop as wake_nucleo

    root = os.path.join(gestion, "inbox")
    try:
        tope = float(umbrales.leer(gestion).get("vigia_huella_mb", 2048))
    except (TypeError, ValueError):
        tope = 2048.0
    ahora = ahora or datetime.datetime.now().astimezone()
    filas = _procesos() if filas is None else filas
    if activos is None:
        try:
            _, activos = wake_nucleo.vivos_en(root)
        except Exception:
            activos = []
    vivos = [(os.path.realpath(e["directory"]), e) for e in activos or []
             if e.get("directory") and os.path.isabs(e["directory"])]
    if matar is None:
        matar = lambda pgid, sig: os.killpg(pgid, sig)
    if avisar is None:
        avisar = lambda destino, texto: ruteo.enviar(root, "resultado", "check", texto, pm=destino)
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
    """Días despiertos desde la última actividad de la línea (tip o registro)."""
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
    return reposo.minutos_despierto(max(momentos), time.time()) / 1440 if momentos else None


def restos_de_lineas(root: str, repo: str) -> list[str]:
    """Restos que el fondo NO recoge: ramas huérfanas, activas abandonadas y
    registros a medias. Una línea integrada la cierra `motor_reconciliar`;
    aquí solo se detecta lo que necesita decisión humana.
    """
    import messaging.mailbox as inbox
    dev_worktree = str(_paths.ruta_nueva("dev_worktree"))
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
        sha_main = refmain.sha(project, git=_git)
        for branch in sorted(vivas):
            name = por_rama.get(branch)
            if name is None:
                restos.append(
                    f"rama huerfana {branch} en {project} (sin registro de linea): "
                    f"retirala con `git -C {project} branch -D {branch}` "
                    f"(si esta en un worktree, retiralo primero: `git -C {project} worktree list`)")
                continue
            datos = registros[name]
            if not sha_main or not inbox._linea_activa(datos):
                continue  # inactiva: la recoge el fondo; sin main: sin conclusión
            if _commits_propios(project, branch, sha_main):
                continue
            if lineas_vivas.linea_con_pedido_vivo(root, name):
                continue  # pedido vivo, no se descarta
            quieta = _dias_quieta(root, name, project, branch)
            if quieta is not None and quieta > LINEA_ABANDONADA_DIAS:
                restos.append(
                    f"linea {name} (activa) sin commits propios sobre main desde hace "
                    f"{quieta:.0f} dias: descartala con `python3 {dev_worktree} linea "
                    f"descartar {root} --linea {name} --motivo \"linea quieta sin commits propios\"`")
        for name, datos in sorted(registros.items()):
            if not inbox._linea_activa(datos) or (datos.get("branch") or "") in vivas:
                continue
            if datos.get("project") != project and os.path.realpath(datos.get("project") or "") != project:
                continue
            if os.path.isdir(datos.get("directory") or ""):
                continue
            restos.append(
                f"linea {name} (activa) sin rama ni worktree: el registro quedo a medias; "
                f"complétalo con `python3 {dev_worktree} linea descartar "
                f"{root} --linea {name} --motivo \"registro sin rama ni worktree\"`")
    return restos







# CORTE-CAPAS-FONDO R3: el formato y la lectura del gate bajaron a core.sweep_primitives.
# Se reexportan con el mismo nombre: ninguna casa copia la función.
_TOPE_AVISO_PR = _fondo._TOPE_AVISO_PR
_gate_resumen = _fondo._gate_resumen
linea_aviso_pr = _fondo.linea_aviso_pr


def _avisar_restos(root: str, repo: str) -> list[str]:
    """Avisa al PO solo de los restos nuevos (dedup por buzón, `items_nuevos`)."""
    restos = restos_de_lineas(root, repo)
    lineas_vivas.avisar_nuevos(
        root, _RESTOS_AVISO, restos,
        lambda nuevos: "[encargo] restos del ciclo de lineas (requieren decisión):\n"
        + "\n".join(f"- {r}" for r in nuevos), lineas_vivas.clave_resto)
    return restos


def _avanzar_checkout_registrado(repo: str, casa: str | None = None) -> list[str]:
    """CHECKOUT-AL-DIA: el checkout de main sigue a origin/main en esta pasada.

    Llama al mismo punto que `mergear`/`cerrar` (`dw.nucleo._traer_main`,
    fetch + `_avanzar_main`): avance directo, sin reescribir historia. Con
    cambios con seguimiento o main divergente `_avanzar_main` se niega: la
    negativa sigue en el log y además entrega un ítem al mismo dedup de los
    restos. Nunca una excepción que tumbe el barrido ni un toque al checkout.
    """
    if not repo:
        return []
    regs = proyectos.leer(casa=casa)
    real = os.path.realpath(os.path.abspath(repo))
    if real not in {os.path.realpath(r) for r in regs}:
        return []
    gestion_de = next((datos.get("gestion") for r, datos in regs.items()
                       if os.path.realpath(r) == real), None)
    root = os.path.join(os.path.realpath(gestion_de), "inbox") if gestion_de else ""

    def avisar(claves: list[str]) -> None:
        if root and os.path.isdir(root):
            lineas_vivas.avisar_nuevos(root, _CHECKOUT_AVISO, claves, lambda nuevos: "\n".join(nuevos))

    dw_nucleo = None
    try:
        from worktree import state as dw_nucleo
        dw_nucleo._traer_main(repo)
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "sin causa"
        por_cambios = dw_nucleo is not None and isinstance(exc, dw_nucleo.CheckoutConCambios)
        por_divergencia = "diverge" in detalle.lower()
        if por_cambios or por_divergencia:
            ruta = getattr(exc, "checkout", None) or repo
            try:
                atraso = int(dw_nucleo.git(repo, "rev-list", "--count", "HEAD..origin/main"))
            except (AttributeError, TypeError, ValueError):
                atraso = 0
            avisar([f"[decisión] checkout {ruta} trabado: {detalle}, "
                    f"{atraso} commits detrás de origin/main — "
                    f"revisa los cambios rastreados de {ruta} (git diff / git diff --cached), "
                    "respáldalos y sincroniza; nunca stash"])
        return [f"checkout-al-dia: {repo}: no se tocó ({detalle})"]
    avisar([])  # al día: se borra la marca y el próximo bloqueo vuelve a avisar
    return []


def _sincronizar_skill(root: str, repo: str | None = None,
                       casa: str | None = None) -> list[str]:
    """SKILL-SIGUE-MAIN + CHECKOUT-AL-DIA: una vez por pasada, best-effort.

    Sin buzón real no hay avisos que dedup ni sesiones que despertar: los
    candados con roots falsos no lanzan git (protocolo-tests M-49). El checkout
    solo se toca si el repo está registrado (el fondo llama a `barrer` una vez
    por proyecto registrado).
    """
    salidas: list[str] = []
    if os.path.isdir(root):
        try:
            aviso = skill_al_dia.sincronizar(raiz_buzon=root)
        except Exception as exc:
            aviso = "falló: %s" % exc
        if aviso:
            salidas.append(f"skill-al-dia: {aviso}")
    salidas.extend(_avanzar_checkout_registrado(repo, casa=casa))
    return salidas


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


def verificar_harnesses(repo: str, *, correr=None, humo=None, crear=None,
                        gestion_dir=None) -> list[str]:
    """F2: humo por capacidad SOLO si cambio la version del binario.

    `correr`, `humo` y `crear` son los dobles de los candados. Nunca corre en
    el gate: `gestion.en_suite()` corta aqui sin lanzar ningun proceso.
    El estado se escribe en `<gestion>/.sesiones/`.
    """
    if gestion.en_suite():
        return []
    root = wake_nucleo.mailbox_root(repo)
    gestion_dir = gestion_dir or os.path.dirname(os.path.abspath(root))
    adapters = harness._dir_adapters()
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


# RUST-32: the check mark lives here now; state_notices is gone.
BARRIDO_MARCA = ".barrido-check"
# PULSO-RELOJES: la cadencia vive en `umbrales.POR_DEFECTO`, que es el único
# registro (`umbrales.RELOJES` son sus claves de intervalo).


def check_y_archivar(repo: str, root: str) -> list[str]:
    """Single notice drain plus archive, once per cadence; never breaks the sweep.

    RUST-32: the only notice call point. `relay avisos pasar` drains the
    transition outbox and expires obligations; the archive is the retained
    non-notice logic.
    """
    if not os.path.isdir(root):
        return []
    t0 = costo_fondo.ahora_ms()
    try:
        if time.time() - os.path.getmtime(os.path.join(root, BARRIDO_MARCA)) < umbrales.POR_DEFECTO["kick_intervalo_s"]:
            costo_fondo.anotar("sweep", root, t0, "omitido: barrido reciente")
            return []
    except OSError:
        pass
    try:  # the check prints its flags and escalates overdue obligations (R3)
        inbox.main(["check", root, "--sin-barrido"])
    except (Exception, SystemExit) as exc:
        print(f"inbox check: {exc}", file=sys.stderr)
    try:
        salidas = list(archivar.archive(repo, tables=True))
        try:
            open(os.path.join(root, BARRIDO_MARCA), "w").close()
        except OSError:
            pass
    except (Exception, SystemExit):
        costo_fondo.anotar("sweep", root, t0, "error")
        raise
    for linea in salidas:
        wake_nucleo.log(root, "archivo", linea)
    costo_fondo.anotar("sweep", root, t0, "hizo")
    costo_fondo.anotar("check", root, t0, "hizo")
    marcar_barrido(repo)
    return salidas


def reloj_check(repo: str, root: str, *, ahora=None) -> list[str]:
    """Event-driven check clock: cadence gate, then the single drain path.

    RUST-32: no clock-stopped notice here; overdue obligations escalate in
    `relay avisos pasar` itself.
    """
    t0 = costo_fondo.ahora_ms()
    try:
        try:
            ultimo = os.path.getmtime(os.path.join(root, BARRIDO_MARCA))
        except OSError:
            ultimo = 0.0
        cadencia = umbrales.POR_DEFECTO["kick_intervalo_s"]
        ahora_ts = float(ahora) if isinstance(ahora, (int, float)) else time.time()
        if ahora_ts - ultimo < cadencia:
            return []
        return check_y_archivar(repo, root)
    except (Exception, SystemExit):
        costo_fondo.anotar("sweep", root, t0, "error")
        raise


BARRIDO_LOCK = ".barrido.lock"


@contextlib.contextmanager
def _exclusivo(root: str):
    """Un solo barrido por buzón (decisión (d): el líder pasó a ser un flock): sin
    espera; quien llega con el candado tomado sale. Sin candado usable, la
    disponibilidad manda."""
    import fcntl
    try:
        f = open(os.path.join(root, BARRIDO_LOCK), "a")
    except OSError:
        yield True
        return
    with f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            yield False
            return
        yield True


def kick(root: str) -> list[str]:
    """Disparo desde `inbox check` de cada PM: tick en el acto; barrido con cadencia."""
    if (project := next((e.get("project") for e in inbox.launch_records(root)
                         if e.get("project") and os.path.isdir(e["project"])), None)):
        _tick_gestion(root, project)
    try:
        if time.time() - os.path.getmtime(os.path.join(root, BARRIDO_MARCA)) < umbrales.POR_DEFECTO["kick_intervalo_s"]:
            return ["barrido reciente, se omite este"]
    except OSError:
        pass
    if not project:
        return []
    return [f"barrido disparado: {project}"] + barrer(project)

def barrer(repo: str, **kw) -> list[str]:
    repo = wake_nucleo.repo_arg(repo)
    with _exclusivo(root := wake_nucleo.mailbox_root(repo)) as mio:
        return _barrer(repo, root, **kw) if mio else ["otro barrido en curso, se omite este"]


def _barrer(repo: str, root: str, *, ahora=None, tabla=None, leer=None, send=None, casa=None) -> list[str]:
    adapters = harness._dir_adapters()
    registros = pm_sessions.registry(root)
    # RECIBO-HUERFANO-SE-RETIRA: el retiro es del barrido, no de las lecturas
    # (`lanzables`, panel, `check`). Una sola vez por pasada, antes de evaluarlas.
    from messaging import store as motor_recibos
    try:
        motor_recibos.retirar_huerfanos(root)
    except (Exception, SystemExit):
        pass  # fail-closed: un puerto caído no tumba la pasada ni inventa muerte

    por_harness: dict[str, list[str]] = {}
    for pm, entry in registros.items():
        if not isinstance(entry, dict) or not entry.get("id") or entry.get("creating"):
            continue
        # El núcleo no nombra ningún harness: solo enruta lo que el registro dice.
        nombre = entry.get("harness")
        if not nombre:
            continue
        por_harness.setdefault(nombre, []).append(pm)

    salidas: list[str] = []
    try:
        # FOCO-COHERENTE: una sola vez por pasada, antes de que el juez lea.
        salidas.extend(foco.foco_coherente(repo, root))
        salidas.extend(_sincronizar_skill(root, repo, casa=casa) + verificar_harnesses(repo))  # una vez por pasada
        for nombre, buzones in sorted(por_harness.items()):
            h = (modulo := harness.cargar(adapters, nombre)).crear(root)
            salidas.extend(servicio_fresco.revision_servicio(root, nombre, modulo, h, ahora=ahora, tabla=tabla, leer=leer, enviar=send, casa=casa))
            propios = getattr(modulo, "_propios_barrido", lambda _repo: ())(repo)
            vigilar.ciclo(h, root, propios=propios)
        motor.despertar(root)
        salidas.extend(f"lote: {r}" for r in _lote.revisar(root, repo))  # LOTE-CHICOS: reintenta sin reloj propio
        salidas.extend(f"restos: {r}" for r in _avisar_restos(root, repo))
        # GESTION-COMMITEADA: al final de la pasada, después de todos los escritos.
        salidas.extend(_commitear_pendiente(repo))
    finally:
        # A prior stage error never skips the single drain pass.
        try:
            salidas.extend(check_y_archivar(repo, root))
        except (Exception, SystemExit):
            pass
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


def _tick_gestion(root: str, project: str) -> list[str]:
    from worktree.state import lanzar_modulo
    lanzar = lanzar_modulo()  # perezoso: el núcleo no se importa para barrer sin tick
    try:
        sid = lanzar.tick(root, project=project)
    except (Exception, SystemExit) as exc:
        return [f"tick: error ({exc})"]
    return [f"tick: {sid}"] if sid else []


def _pasada_barrido_fondo(casa: str | None) -> list[str]:
    """Fase 1: barrer y despertar cada proyecto, anotando el turno de la pasada."""
    turno = proyectos.avanzar_turno(casa=casa)
    salidas = []
    registrados = proyectos.lista(casa=casa)
    if not registrados:
        return [f"vuelta {turno}: sin proyectos registrados"]
    # STATUS-SINCRONIZADO: el fondo escribe el estado; un fallo no tumba la pasada.
    import board.status as status
    for gr in proyectos.gestiones(casa=casa):
        try:
            status.sincronizar(gr)
        except (Exception, SystemExit) as exc:
            salidas.append(f"{gr}: sincronizar: error ({exc})")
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
        gestion = entry.get("gestion", "")
        if gestion and os.path.isdir(buzon := os.path.join(gestion, "inbox")):
            salidas.extend(f"{repo}: {linea}" for linea in _tick_gestion(buzon, repo))
            # DEMANDA-DEL-BARRIDO: una foto por pasada, con evaluación perezosa.
            # Best-effort: sin foto el lector cierra fail-closed (hay demanda).
            try:
                import board.launchable as lanzables
                lanzables.escribir_demanda(gestion, turno=turno)
            except (Exception, SystemExit):
                pass
    return salidas


def barrer_fondo(casa: str | None = None) -> list[str]:
    """`RunAtLoad` del job (FONDO-A-EVENTOS parte 6): reconcilia una vez lo que no
    tiene evento propio —barrido, STATUS, tick, cola del gate— y sale. Sin reloj:
    lo demás lo dispara su evento y el `inbox check` de cada PM."""
    # LOG-FONDO-ROTA: al inicio de la pasada; la suite no toca el log real.
    if not gestion.en_suite():
        import sweep.log_rotate as log_fondo_rota
        log_fondo_rota.rotar_log_fondo(casa)
    try:
        salidas = _pasada_barrido_fondo(casa)
    except (Exception, SystemExit) as exc:
        salidas = [f"fase 1: error ({exc})"]
    import gate.queue as gate_cola
    try:
        salidas.append(f"gate: {len(gate_cola.drenar(proyectos.gestiones(casa=casa)))} drenados")
    except (Exception, SystemExit) as exc:
        salidas.append(f"gate: error ({exc})")
    return salidas


def main(argv: list[str] | None = None) -> int:
    import sweep.machine_sweep as barrido_maquina  # BARRIDO-MAQUINA: una pasada con cuota por proyecto
    reposo_macos.instalar()  # RELOJ-SIN-REPOSO R3: fuente de reposo desde el arranque del barrido
    argv = sys.argv[1:] if argv is None else argv
    if "--fondo" in argv or (len(argv) == 2 and argv[0] == "--kick"):
        motivo = consumidor.negar_desde_dev("barrido", os.getcwd())
        if motivo:
            print(motivo)
            return 0
    if argv == ["--fondo"]:
        print("\n".join(barrido_maquina.en_celda(barrer_fondo)) or "sin proyectos registrados")
        return 0
    if len(argv) == 2 and argv[0] == "--kick":
        print("\n".join(kick(argv[1])))
        return 0
    if not argv or any(a.startswith("-") for a in argv):
        print("uso: barrido.py [--fondo | --kick <buzon> | <repo> ...]", file=sys.stderr)
        return 2
    print("\n".join(barrido_maquina.barrer_maquina(argv)) or "sin proyectos con trabajo")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

# Hogar real en core.sweep_primitives; watch reexporta el mismo objeto para lectores `vigilar.*`.
CANDIDATAS_REAP = _fondo.CANDIDATAS_REAP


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
    if send is not None:
        send(root, roles.po(root), "barrido", texto)
    else:
        ruteo.enviar(root, "decision", "barrido", texto)
    return texto


