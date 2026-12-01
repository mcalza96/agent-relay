"""CORTE-CAPAS-MAILBOX: lecturas del sistema que el buzón necesita sin subir de capa.

Tres primitivas que antes vivían en sweep/ y wakeup/ y que el buzón consultaba
desde la capa 1. La definición baja aquí (capa 0) y los módulos de arriba
reexportan: una sola copia, sin cambio de comportamiento.
"""
from __future__ import annotations

import fnmatch
import glob
import json
import os
import re
import subprocess

import core.projects as proyectos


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


ESTADO_SERVICIO = "servicio_obsoleto"


def alarma_servicio(casa=None):
    """Flag de `check`: obsoleto con devs vivos nunca se reinicia solo."""
    datos = proyectos._leer_estado(casa)
    return [f"servicio {n} obsoleto (pid {f.get('pid')}) con {f.get('vivos')} devs vivos: "
            "sin reinicio, se reintenta en la próxima pasada"
            for n, f in sorted((datos.get(ESTADO_SERVICIO) or {}).items())]


def _tabla_cwd() -> dict[int, str]:
    """{pid: cwd} de todos los procesos, en una sola llamada de solo lectura."""
    try:
        r = subprocess.run(["lsof", "-a", "-d", "cwd"],
                           capture_output=True, text=True)
    except Exception:
        return {}
    if r.returncode:
        return {}
    tabla: dict[int, str] = {}
    for ln in (r.stdout or "").splitlines():
        partes = ln.split(None, 8)
        if len(partes) != 9 or partes[0] == "COMMAND" or partes[3] != "cwd":
            continue
        try:
            tabla[int(partes[1])] = os.path.realpath(partes[8])
        except ValueError:
            continue
    return tabla


def _en_worktree(vistos: dict[int, str], top: str) -> list[int]:
    """Pids de la tabla con cwd dentro de `top` (ya con realpath)."""
    return sorted(p for p, c in vistos.items()
                  if c == top or c.startswith(top + os.sep))


def procesos_en_worktree(directorio: str, tabla=None) -> list[int]:
    """Pids con cwd dentro de `directorio`; nunca fuera de él.

    `tabla` ({pid: cwd}) es el doble de los tests; por defecto se lee del
    sistema. Solo lectura: no mata nada.
    """
    top = os.path.realpath(directorio)
    if tabla is None:
        vistos = _tabla_cwd()
    else:
        try:
            vistos = {int(p): os.path.realpath(c) for p, c in dict(tabla).items()}
        except Exception:
            return []
    return _en_worktree(vistos, top)


# CORTE-CAPAS-BOARD R8: la ventana de duraciones y los congelamientos bajan
# aquí desde core.records para sacar ese archivo del tope R5. Una sola
# definición, sin copias y sin cambio de comportamiento; records.py reexporta
# los mismos nombres para que ningún llamador cambie.

# Ventana de duraciones (antes `gate/boundary.py`).
DURACIONES = "duraciones-tests.jsonl"
VENTANA_TEST = 5

def _ventana_por_id(datos: dict, ventana: int) -> dict:
    """Últimas `ventana` entradas por clave: única definición de la ventana."""
    return {k: v[-ventana:] for k, v in datos.items()}


def indices_ventana_duraciones(lineas, ventana: int = VENTANA_TEST) -> set[int]:
    """Índices de las últimas `ventana` líneas por id de un JSONL de duraciones."""
    por_id: dict[str, list[int]] = {}
    for i, linea in enumerate(lineas):
        try:
            id_test = json.loads(linea)["id"]
        except (ValueError, KeyError, TypeError):
            continue
        if not isinstance(id_test, str):
            continue
        por_id.setdefault(id_test, []).append(i)
    return {i for indices in _ventana_por_id(por_id, ventana).values()
            for i in indices}


# Congelamientos declarados en `decisiones/` (antes `worktree/freeze.py`).
_CONGELA_RE = re.compile(r"(?im)^congela\s*:\s*(.+?)\s*$")
_CONGELA_PARA_RE = re.compile(r"(?im)^congela-para\s*:\s*(.+?)\s*$")
_CONGELA_DUENO_RE = re.compile(r"(?im)^congela-due[ñn]o\s*:\s*(.+?)\s*$")
_CONGELA_ESTADO_RE = re.compile(r"(?im)^estado\s*:\s*(.+?)\s*$")


def congelamientos(gestion_dir: str) -> list[tuple[str, list[str], set[str]]]:
    """[(decisión, globs, exentos)] con congelamiento vigente."""
    out = []
    try:
        rutas = sorted(glob.glob(os.path.join(gestion_dir, "decisiones", "*.md")))
    except Exception:
        return []
    for ruta in rutas:
        try:
            with open(ruta, encoding="utf-8") as f:
                texto = f.read()
        except OSError:
            continue
        m = _CONGELA_ESTADO_RE.search(texto)
        estado = (m.group(1).strip().lower() if m else "")
        if not (estado.startswith("vigente") or estado.startswith("temporal")):
            continue
        mc = _CONGELA_RE.search(texto)
        if not mc:
            continue
        globs = [g for g in re.split(r"[,\s]+", mc.group(1).strip()) if g]
        if not globs:
            continue
        exentos = set()
        for rx in (_CONGELA_PARA_RE, _CONGELA_DUENO_RE):
            me = rx.search(texto)
            if me:
                exentos.update(t for t in re.split(r"[,\s]+", me.group(1).strip()) if t)
        out.append((os.path.basename(ruta), globs, exentos))
    return out


def congelado(gestion_dir: str, archivos, ticket: str) -> str | None:
    """El congelamiento que `ticket` rompería al tocar `archivos`, o None."""
    if not archivos or not ticket:
        return None
    for decision, globs, exentos in congelamientos(gestion_dir):
        if ticket in exentos:
            continue
        for patron in globs:
            for a in sorted(archivos):
                if fnmatch.fnmatchcase(a, patron) or fnmatch.fnmatchcase(a.lstrip("./"), patron):
                    return (f"la decisión {decision} congela `{patron}` "
                            f"y {ticket} toca `{a}`")
    return None


# RECIBOS-SIN-BARRIDO-CUADRATICO: la firma barata baja aquí (capa 0). Los
# recibos archivados no se tocan para firmar: manda el mtime de su carpeta,
# porque todo escritor usa `os.replace`. Los vivos son pocos y sí se miran,
# así que una reescritura en su lugar también se ve.
_recibos_por_firma: dict = {}


def firma_recibos(root: str) -> tuple:
    """Firma del conjunto de recibos, sin `stat` a los archivados."""
    from core.records import LANZAR_DIR  # perezoso: records ya importa este módulo
    base = os.path.join(root, LANZAR_DIR)
    vivos, archivo = [], []
    try:
        with os.scandir(base) as entradas:
            for e in entradas:
                if e.name.endswith(".delivery") and e.is_file():
                    s = e.stat(follow_symlinks=False)
                    vivos.append((e.name, s.st_mtime_ns, s.st_size))
    except OSError:
        pass
    try:
        with os.scandir(os.path.join(base, "archivo")) as entradas:
            for e in entradas:
                if e.is_dir(follow_symlinks=False):
                    archivo.append((e.name, e.stat(follow_symlinks=False).st_mtime_ns))
    except OSError:
        pass
    try:
        carpeta = os.stat(base).st_mtime_ns
    except OSError:
        carpeta = 0
    return carpeta, tuple(vivos), tuple(archivo)


def indice_recibos_de(root: str) -> dict:
    """El índice (id → (datos, ruta)) se arma una vez por firma, no por pedido."""
    from core.records import recibos as leer_recibos  # perezoso: ver arriba
    ck, sello = os.path.realpath(root), firma_recibos(root)
    anterior = _recibos_por_firma.get(ck)
    if anterior is None or anterior[0] != sello:
        indice = {pid: (datos, str(path)) for pid, datos, path in leer_recibos(root)}
        anterior = _recibos_por_firma[ck] = (sello, indice)
    return anterior[1]


def lector_recibos_de(root: str):
    """La foto del refresco que comparten las lecturas de una sola llamada."""
    from worktree import state_store as motor  # perezoso: worktree.state_store importa core.records
    return motor.MemoLectura(os.path.dirname(os.path.abspath(root)))


def finales_recibos(indice: dict) -> set:
    """Ids con recibo archivado o en estado final: no se evalúan."""
    from core.records import FINAL  # perezoso: ver arriba
    return {pid for pid, (datos, path) in indice.items()
            if datos.get("status") in FINAL or os.sep + "archivo" + os.sep in path}
