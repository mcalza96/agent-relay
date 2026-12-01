#!/usr/bin/env python3
"""VIGIA-MECANICO: las alarmas del PO que salen de una pasada que ya corre.

No hay reloj ni marca nuevos: el reloj del check llama a `reloj_parado`, la
cola llama a `cola_aviso` y `alarmas` se evalúa en la misma pasada de `check`.
Todo el dedup vive en `ruteo.enviar(hecho=, objeto=, head=)`: un aviso por
hecho, sin archivos propios. Sin novedad no se escribe nada.
"""
from __future__ import annotations

import datetime
import hashlib
import json
import os
import time

import estado_avisos
import pid_vivo
import roles
import ruteo
import umbrales
from core import records as _records
from core import session_archive as _archivo

RELOJ = "vigia:reloj"
COLA = "vigia:cola"
MAIN_ROJO = "vigia:main-rojo"
HASH_VIEJO = "vigia:hash-viejo"
GENERADOS = ("README.md", "ORG.md", "FLUJO.md")
ARCHIVO_ROJO = "base-roja.json"
# Un pedido que ya cita el test es arreglo en curso, también si está en espera.
EN_GATE = frozenset(_records.GATE_VIVOS) | {"espera"}
ESTADOS_ARREGLO = frozenset({"lanzado", "delivered"})


def _ts(ahora):
    """Epoch segundos: datetime, número o None (ahora)."""
    if ahora is None:
        return time.time()
    if isinstance(ahora, datetime.datetime):
        return ahora.timestamp()
    return float(ahora)


def gestion_de(root: str) -> str:
    """La gestión de un buzón (`<gestion>/inbox`), sin abrir config."""
    base = os.path.abspath(root)
    return os.path.dirname(base) if os.path.basename(base) == "inbox" else base


def _ya_avisado(root: str, texto: str) -> bool:
    """¿El mismo texto ya está en el buzón del PO? (lectura pública, sin índice)."""
    import inbox  # diferido: `inbox` importa `gate_cola`, que importa este módulo
    plano = " ".join(texto.split())
    try:
        return any(plano in " ".join((m.text or "").split())
                   for m in inbox.messages(root, roles.po(root)))
    except (OSError, ValueError):
        return False


def _enviar(root: str, texto: str, *, hecho: str, objeto, head) -> str | None:
    """Un [bloqueo] al PO; la dedup por hecho/objeto/head la remata `ruteo`."""
    if _ya_avisado(root, texto):
        return None
    return ruteo.enviar(root, "bloqueo", "vigia", texto,
                        hecho=hecho, objeto=str(objeto), head=str(head))


def reloj_parado(root: str, marca_ts) -> str | None:
    """Aviso al PO por el episodio de reloj parado, con la hora de la marca."""
    hora = int(float(marca_ts))
    texto = f"[bloqueo] reloj del check parado desde {hora} ({root})"
    return _enviar(root, texto, hecho=RELOJ, objeto=root, head=hora)


def cola_aviso(root: str, gestion: str, pedido: dict, que: str, espera: float,
               tope: float, ahora: float, marcar) -> tuple[list[str], list[str]]:
    """(líneas, flags) del aviso único: encolado viejo o corriendo sin dueño.

    La rama `encolado` conserva el aviso de `seccion_check` tal cual; la rama
    `corriendo` es la que faltaba. Un pid vivo calla: el trabajo avanza.
    """
    lineas, flags = [], []
    id_ = pedido.get("id")
    if (pedido.get("estado") == "encolado" and espera > tope
            and not pedido.get("avisado_tope")):
        texto = (f"[aviso] gate {id_} ({que}, {pedido.get('quien') or 'sin-dueno'}) lleva "
                 f"{espera:.0f} s en espera sin correr (tope {tope:g} s)")
        try:
            ruteo.enviar(root, "estado", "check", texto)
            marcar(gestion, id_)
            flags.append(f"PO: gate {id_} en espera {espera:.0f} s")
        except Exception as exc:
            lineas.append(f"  {id_}: sin aviso al PO ({exc})")
        return lineas, flags
    if pedido.get("estado") == "corriendo" and espera > tope:
        vivos = [p for p in (pedido.get("dueno"), pedido.get("drenador"))
                 if p and pid_vivo.pid_vivo(p)]
        if not vivos:
            desde = int(float(pedido.get("encolado_ts", ahora)))
            texto = (f"[aviso] gate {id_} ({que}, {pedido.get('quien') or 'sin-dueno'}) "
                     f"corriendo sin dueño vivo ni avance desde {desde}")
            try:
                if _enviar(root, texto, hecho=COLA, objeto=id_, head=desde):
                    flags.append(f"PO: gate {id_} corriendo sin avance {espera:.0f} s")
            except Exception as exc:
                lineas.append(f"  {id_}: sin aviso al PO ({exc})")
    return lineas, flags


def _cita_test(fila: dict, test: str) -> bool:
    """¿Algún campo de la fila nombra el test? (sin campo nuevo en el registro)."""
    return test in json.dumps(fila, ensure_ascii=False, default=str)


def _arreglo_en_curso(root: str, gestion: str, test: str) -> bool:
    for _pid, datos, _ruta in _records.recibos(root):
        if datos.get("status") in ESTADOS_ARREGLO and _cita_test(datos, test):
            return True
    for fila in _records.gate_leer(gestion):
        if fila.get("estado") in EN_GATE and _cita_test(fila, test):
            return True
    return False


def main_red_alarm(root: str, *, proyecto=None, ahora=None) -> list[str]:
    """Un [bloqueo] por test rojo de main viejo sin pedido que lo cite.

    La marca es la que escribe el rojo en `.sesiones/base-roja.json`; esta
    función solo la lee (sha, desde, tests) y no corre ningún test ni git.
    """
    gestion = proyecto or gestion_de(root)
    ruta = os.path.join(gestion, ".sesiones", ARCHIVO_ROJO)
    try:
        with open(ruta, encoding="utf-8") as archivo:
            datos = json.load(archivo)
    except (OSError, ValueError):
        return []
    if not isinstance(datos, (dict, list)):
        return []
    filas = datos if isinstance(datos, list) else [datos]
    umbral = float(umbrales.leer(root).get(
        "main_rojo_min", umbrales.POR_DEFECTO["main_rojo_min"])) * umbrales.SEG_POR_MIN
    ts = _ts(ahora)
    emitidas = []
    for fila in filas:
        if not isinstance(fila, dict):
            continue
        sha = str(fila.get("sha") or "")
        desde = float(fila.get("desde") or fila.get("ts") or 0)
        if not sha or not desde or ts - desde <= umbral:
            continue
        tests = fila.get("tests") or fila.get("fallos") or []
        if isinstance(tests, str):
            tests = [tests]
        for test in tests:
            if _arreglo_en_curso(root, gestion, str(test)):
                continue
            texto = f"[bloqueo] main rojo {sha[:12]} sin arreglo en curso: {test}"
            if _enviar(root, texto, hecho=MAIN_ROJO, objeto=str(test), head=sha):
                emitidas.append(str(test))
    return emitidas


def hash_vigente(proyecto: str | None) -> str | None:
    """Hash del árbol generado vigente, con la misma regla que `relay`."""
    if not proyecto:
        return None
    base = os.path.join(proyecto, ".agent-relay")
    rutas = [os.path.join(base, nombre) for nombre in GENERADOS]
    if not all(os.path.isfile(ruta) for ruta in rutas):
        return None
    suma = hashlib.sha256()
    for ruta in rutas:
        with open(ruta, encoding="utf-8") as archivo:
            suma.update(archivo.read().encode("utf-8"))
        suma.update(b"\x00")
    return suma.hexdigest()


def hash_alarm(root: str, *, proyecto=None, ahora=None) -> list[str]:
    """Un [bloqueo] al PO por rol registrado que sigue en un hash viejo."""
    gestion = gestion_de(root)
    if proyecto is None:
        proyecto = estado_avisos.repo_de(root)
    vigente = hash_vigente(proyecto)
    if not vigente:
        return []
    por_rol: dict[str, set[str]] = {}
    for fila in _archivo.registrados(gestion):
        rol = str(fila.get("rol") or "").lower()
        buzon = str(fila.get("buzon") or "")
        clave = rol if rol in ("po", "pm") else (buzon if buzon.startswith("PM-") else "")
        if not clave:
            continue
        por_rol.setdefault(clave, set()).add(str(fila.get("hash") or ""))
    avisadas = []
    for clave, hashes in sorted(por_rol.items()):
        if vigente in hashes:  # ya se re-registró: las filas viejas son historia
            continue
        for declarado in sorted(h for h in hashes if h):
            texto = (f"[bloqueo] rol {clave} registrado con hash viejo "
                     f"{declarado[:12]} de .agent-relay/")
            if _enviar(root, texto, hecho=HASH_VIEJO, objeto=clave, head=declarado):
                avisadas.append(f"{clave}:{declarado[:12]}")
    return avisadas


def alarmas(root: str, gestion: str, ahora=None) -> list[str]:
    """Las dos alarmas de la pasada de check que no viven en el reloj ni en la cola."""
    lineas = []
    por_test = main_red_alarm(root, proyecto=gestion, ahora=ahora)
    if por_test:
        lineas.append(f"vigia: main rojo sin arreglo: {', '.join(por_test[:3])}")
    por_rol = hash_alarm(root, ahora=ahora)
    if por_rol:
        lineas.append(f"vigia: registro con hash viejo: {', '.join(por_rol)}")
    return lineas
