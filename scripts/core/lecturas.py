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


def finales_recibos(indice: dict) -> set:
    """Ids con recibo archivado o en estado final: no se evalúan."""
    from core.records import FINAL  # perezoso: ver arriba
    return {pid for pid, (datos, path) in indice.items()
            if datos.get("status") in FINAL or os.sep + "archivo" + os.sep in path}


# --- Vida del recibo (RUST-93B2-HUBS): cliente delgado, mudado de `messaging.store` ---
#
# El binario decide (`relay motor vida.estado` y `relay request show`);
# aquí solo se arman la carga y la reserva del puerto, como antes. El índice
# de archivos ya vivía aquí (`indice_recibos_de`, con su caché por firma):
# la foto por firma del puente lo reusa y solo pisa el contenido con el lote.

_recibos_puente_por_firma: dict = {}


def _recibos_de(root: str) -> dict:
    """Foto barata por firma; el contenido lo pisa el puente cuando responde."""
    from core import rust_puente  # perezoso: el puente es cliente, no capa 0
    ck, sello = os.path.realpath(root), firma_recibos(root)
    anterior = _recibos_puente_por_firma.get(ck)
    if anterior is None or anterior[0] != sello:
        indice = indice_recibos_de(root)
        try:  # PANEL-RECIBOS-LOTE: una llamada al puente; el archivo repone si falla
            lote = rust_puente.llamar("request show", {"ids": list(indice),
                                                       "inbox": str(root)})["recibos"]
        except (RuntimeError, KeyError, TypeError):
            lote = {}
        recibos = {}
        for pid, (datos, path) in indice.items():
            dato = lote.get(pid) if isinstance(lote, dict) else None
            if isinstance(dato, dict):
                datos = dato
            if isinstance(datos, dict):
                recibos[pid] = (datos, path)
        anterior = _recibos_puente_por_firma[ck] = (sello, recibos)
    return anterior[1]


def mostrar_recibo(root: str, pid: str) -> dict | None:
    """Lector único: `relay request show`; el `.delivery` gana aquí también."""
    from core import rust_puente  # perezoso: ver arriba
    if not pid:
        return None
    try:
        datos = rust_puente.llamar("request show", {"id": pid, "inbox": str(root)})
    except RuntimeError:  # sin binario, o uno instalado más viejo que `request show`
        found = indice_recibos_de(root).get(pid)
        datos = found[0] if found else None  # misma respuesta: el archivo gana en el puente también
    return datos if isinstance(datos, dict) else None


def _entrada_recibo(root: str, pedido, lector=None) -> dict:
    if isinstance(pedido, dict):
        return pedido
    from core.records import launch_records  # perezoso: records ya importa este módulo
    pid = str(pedido)
    registros = lector.lanzamientos(root) if lector is not None else launch_records(root)
    return next((e for e in registros if e.get("id") == pid), {"id": pid})


def _recibo_de(root: str, pid, ticket, ruta=None, lector=None) -> dict | None:
    if not pid and not ticket:
        return None
    objetivo = os.path.basename(str(ruta)) if ruta else None
    if lector is not None:
        if pid:
            found = lector.recibos(root).get(pid)
            if found:
                return found[0]
            if objetivo:
                return lector.por_ruta(root).get(objetivo)
            return None
        return lector.por_ticket(root).get(ticket, (None,))[0] if ticket else None
    if pid:
        datos = mostrar_recibo(root, pid)
        if datos is None:
            # Legado con id interno distinto del archivo: la foto lo indexa igual.
            datos = _recibos_de(root).get(pid, (None,))[0]
        if datos is not None:
            return datos
        if not objetivo:
            return None
        return next((d for d, p in _recibos_de(root).values()
                     if os.path.basename(p) == objetivo), None)
    if ticket:
        return next((datos for datos, _ in _recibos_de(root).values()
                     if datos.get("ticket") == ticket), None)
    return None


def _nacio_muerta(root: str, entry: dict, puerto) -> bool:
    """Born-dead check: gather the harness observation here (`estado`, and
    `ultimo_turno` only when there is no `wait`), decide in the binary
    (`vida.born_dead`). Any failure answers False (fail-closed: an
    unobservable session keeps blocking)."""
    sid = entry.get("session") if isinstance(entry, dict) else None
    if not sid:
        return False
    try:
        from datetime import datetime, timezone
        from core import rust_puente  # perezoso: ver arriba
        visto = puerto.estado(sid)
        turno = puerto.ultimo_turno(sid) if visto.get("wait") is None else None
        respuesta = rust_puente.llamar("motor", {
            "op": "vida.born_dead", "root": root, "visto": visto, "turno": turno,
            "ahora_iso": datetime.now(timezone.utc).isoformat(timespec="seconds")})
        return bool(respuesta.get("born_dead"))
    except Exception:
        return False


def estado_recibo(root: str, pedido, *, recibo=None, puerto=None, pedidos=None,
           db_path=None, desconocidos=None, lector=None) -> str:
    """Uno de ESTADOS: decide `relay motor` (`vida.estado`).

    Aquí queda solo el puerto del harness: el binario responde `harness`
    cuando la decisión llega a él, y entonces `activas`/`nacio_muerta` deciden.
    """
    from core import rust_puente  # perezoso: ver arriba
    entry = _entrada_recibo(root, pedido, lector)
    carga = {"op": "vida.estado", "root": root, "entry": entry,
             "recibo": _recibo_de(root, entry.get("id"), entry.get("ticket"), recibo, lector)}
    if pedidos is not None:
        carga["pedidos"] = [p for p in pedidos if isinstance(p, dict)]
    r = rust_puente.llamar("motor", carga)
    if r.get("desconocido") and desconocidos is not None:
        desconocidos.append(entry.get("id") or "")
    if not r.get("harness"):
        return r["estado"]
    try:
        if puerto is None:
            import harness as _puerto_mod
            puerto = _puerto_mod.puerto_del_pedido(entry, root, db_path=db_path)
        corriendo = bool(puerto.activas(root, [entry]))
    except Exception:
        if desconocidos is not None:
            desconocidos.append(entry.get("id"))
        return "lanzado"  # fail-closed: sin puerto no se inventa vida ni muerte
    # SESION-NACE-MUERTA: único punto de decisión.
    if corriendo and _nacio_muerta(root, entry, puerto):
        return "sin_entrega"
    return "lanzado" if corriendo else "sin_entrega"
