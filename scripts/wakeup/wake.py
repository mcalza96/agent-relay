#!/usr/bin/env python3
"""Nucleo unico del despertar contra el puerto (WAKE-PUERTO, R2 M-432).

Lee `.pm-sessions.json` y despierta por `Harness.encontrar/estado/enviar`
(mismo bucle que los drivers, sin subprocesos). Sin registro o sin puerto:
linea en `.wakes.log` y sale 0 (hook+check). `--reap` pasa al driver propio.

`migrar()` normaliza y borra legados; el harness se lee de los datos.
"""
from __future__ import annotations

import contextlib
import glob
import hashlib
import json
import os
import re
import subprocess
import sys
import time

from core import paths as _paths  # rutas del paquete movido

sys.path.insert(0, str(_paths.SCRIPTS))
import core.session_archive as archivo_sesiones  # noqa: E402 -- REPARO-REGISTRO: alta con el hash vigente
import core.consumer as consumidor  # noqa: E402
import wakeup.wake_core as nucleo  # noqa: E402
import harness as puerto  # noqa: E402
import launcher.background_cost as costo_fondo  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.projects as proyectos  # noqa: E402 -- REPARO-REGISTRO: repo dueño de la gestión del buzón
from core import hash_tree  # noqa: E402 -- REPARO-REGISTRO: única regla del hash
from core import turn  # noqa: E402
from messaging.store import gestion_de  # noqa: E402
import core.roles as _roles  # noqa: E402 -- ROLES-CONFIG: harness/modelo por rol
import core.thresholds as umbrales  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402

try:
    import core.config as gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore

HARNESS_RE = re.compile(r"^[a-z][a-z0-9-]*$")


def _propio():
    """Harness declarado en la config: una sola fuente, importada tarde para no cerrar ciclos.

    M-975 (D-49, núcleo primero): el núcleo se carga por ruta, no por nombre.
    Un `import lanzar` pelado resolvería al adapter cuando un test antepone
    `adapters/opencode` al `sys.path`, y el adapter ya no define `propio`
    (G-1045). Desde la #693 `scripts/lanzar.py` es un puente: `alias(__name__)`
    registra el módulo canónico en `sys.modules` pero el objeto local del
    puente no tiene `propio`. Se resuelven ruta y nombre con
    `core.paths.script`, igual que `dw/nucleo.lanzar_modulo`, sin pasar por el
    puente ni depender del orden de import de los tests.
    """
    import importlib.util
    from core.paths import script as _script

    modulo = sys.modules.get("lanzar")
    if modulo is not None and hasattr(modulo, "propio"):
        return modulo.propio()
    objetivo = os.path.realpath(str(_script("lanzar")))
    nombre = "_lanzar_nucleo_por_ruta"
    for candidato in ("lanzar", nombre):
        previo = sys.modules.get(candidato)
        if previo is not None and os.path.realpath(
                getattr(previo, "__file__", "") or "") == objetivo:
            modulo = previo
            break
    else:
        spec = importlib.util.spec_from_file_location(nombre, objetivo)
        modulo = importlib.util.module_from_spec(spec)
        sys.modules[nombre] = modulo
        try:
            spec.loader.exec_module(modulo)
        except BaseException:
            sys.modules.pop(nombre, None)
            raise
    if not hasattr(modulo, "propio"):
        raise RuntimeError(
            f"lanzador canónico {objetivo} no define `propio`; no se puede resolver el harness")
    return modulo.propio()


def _harness_de_legado(path: str) -> str | None:
    """El harness de un registro heredado, o None si no es uno.

    Generico para no nombrar harnesses: el reparto solo lee los datos. `pm`
    nombro siempre al propio; el resto del nombre es el harness.
    """
    base = os.path.basename(path)
    if (base == pm_sessions.REGISTRY or not base.startswith(".")
            or not base.endswith("-sessions.json")):
        return None
    stem = base[1:-len("-sessions.json")]
    if not HARNESS_RE.match(stem):
        return None
    return _propio() if stem == "pm" else stem


def _entradas_legado(root: str) -> list[tuple[str, str, str, str, float]]:
    """(ruta, buzon, harness, sid, mtime) de los registros heredados que aun existen."""
    out: list[tuple[str, str, str, str, float]] = []
    for path in glob.glob(os.path.join(root, ".*-sessions.json")):
        harness = _harness_de_legado(path)
        if harness is None:
            continue
        try:
            with open(path, encoding="utf-8") as f:
                data = json.load(f)
        except (OSError, ValueError):
            continue
        if not isinstance(data, dict):
            continue
        try:
            mtime = os.path.getmtime(path)
        except OSError:
            continue
        for buzon, entry in data.items():
            if isinstance(entry, dict):
                if entry.get("creating"):
                    continue  # alta pendiente, aun no es sesion
                sid = entry.get("id")
            else:
                sid = entry
            if isinstance(buzon, str) and isinstance(sid, str) and sid:
                out.append((path, buzon, harness, sid, mtime))
    return out


def migrar(root: str) -> dict:
    """Normaliza el unico in-situ, absorbe los legados y los borra.

    Idempotente: lo registrado gana; sin nada que hacer, no reescribe.
    """
    with pm_sessions.locked(root):
        records = pm_sessions.registry(root)
        cambio = False
        for buzon, entry in list(records.items()):
            if isinstance(entry, str):
                if entry:
                    records[buzon] = {"harness": _propio(), "id": entry}
                    cambio = True
            elif (isinstance(entry, dict) and entry.get("id")
                    and "harness" not in entry):
                entry["harness"] = _propio()
                cambio = True
        legados = sorted(_entradas_legado(root), key=lambda e: e[4], reverse=True)
        for path, buzon, harness, sid, _ in legados:
            if inbox.plain(buzon) not in records:
                records[inbox.plain(buzon)] = {"harness": harness, "id": sid}
                cambio = True
        vistos = {e[0] for e in legados}
        for path in glob.glob(os.path.join(root, ".*-sessions.json")):
            if _harness_de_legado(path) is not None:
                vistos.add(path)
        if cambio or vistos:
            pm_sessions.save(root, records)
            for path in vistos:
                try:
                    os.remove(path)
                except OSError:
                    pass
    return pm_sessions.registry(root)


def registrar_sesion(root: str, buzon: str, harness: str, sid: str) -> dict:
    """Alta por la propia sesion. Relevo: gana el ultimo registro."""
    buzon = inbox.plain((buzon or "").strip())
    inbox.path_of(root, buzon)  # valida el nombre
    harness = (harness or "").strip().lower()
    if harness == _propio():
        raise ValueError(f"{buzon}: {_propio()} se registra con wake.py --pm, no con registrar")
    if not HARNESS_RE.match(harness):
        raise ValueError(f"harness invalido {harness!r}: usa el nombre del puerto registrado")
    sid = (sid or "").strip()
    if not sid:
        raise ValueError("falta el id de sesion (--sesion)")
    migrar(root)  # legado al unico, bajo su propio lock
    with pm_sessions.locked(root):
        records = pm_sessions.registry(root)
        records[buzon] = {"harness": harness, "id": sid}
        pm_sessions.save(root, records)
    return records[buzon]


def config_de_buzon(root: str, buzon: str) -> tuple[str | None, str | None]:
    """(harness, modelo) del rol que ocupa `buzon` (instalación o proyecto)."""
    for rol in sorted(_roles.roles_de_buzon(buzon, root)):
        h, m = _roles.harness_modelo(rol, root)
        if h:
            return h, m
    return None, None


def resolver(root: str, buzon: str) -> tuple[str | None, str | None]:
    """(harness, sid) del buzon. Plano o sin harness (legado) vale el propio."""
    entry = pm_sessions.registry(root).get(inbox.plain(buzon))
    if isinstance(entry, str):
        return (_propio(), entry) if entry else (None, None)
    if not isinstance(entry, dict):
        h, _ = config_de_buzon(root, buzon)
        return h, None
    sid = entry.get("id")
    if not sid:
        return None, None
    return entry.get("harness") or _propio(), sid


def _proyecto_del_buzon(root: str) -> str | None:
    """Repo that declares this mailbox's gestion, without a new list or state."""
    gestion = os.path.dirname(os.path.abspath(root))
    candidatos = (_repo_de(root),
                  proyectos.repo_de(gestion, os.path.dirname(gestion)))
    return next((r for r in candidatos
                 if r and os.path.isdir(os.path.join(r, ".agent-relay"))), None)


def _repo_de(root: str) -> str | None:
    """Repo registered for this mailbox; None when the gestion has none."""
    gestion = os.path.dirname(os.path.abspath(root))
    for entrada in proyectos.lista():
        try:
            if os.path.realpath(entrada.get("gestion") or "") == os.path.realpath(gestion):
                return entrada.get("repo") or None
        except (OSError, ValueError):
            continue
    return None


def reparar_registro(root: str, buzon: str, sesion: str | None,
                     *, hash=None, proyecto=None) -> bool:
    """Re-registra con el hash vigente una sesión que el buzón ya acredita.

    El registro de PMs es la única fuente de acreditación: una sesión que no
    está en `.pm-sessions.json` para este buzón nunca se registra sola. Solo
    reescribe las filas de esa sesión que quedaron con hash viejo; si no tiene
    fila, la da de alta con el rol del buzón. Devuelve True si escribió algo.
    """
    if not sesion:
        return False
    buzon = inbox.plain(buzon)
    if pm_sessions.sesion(root, buzon, resolver(root, buzon)[0]) != sesion:
        return False
    proyecto = proyecto or _proyecto_del_buzon(root)
    if not proyecto:
        return False
    actual = hash if hash is not None else hash_tree.hash_archivos(proyecto)
    if not actual:
        return False
    raiz = os.path.dirname(os.path.abspath(root))
    mias = [f for f in archivo_sesiones.registrados(raiz)
            if f.get("sesion") == sesion]
    roles_viejos = {archivo_sesiones.rol_normalizado(f.get("rol"))
                    for f in mias if str(f.get("hash") or "") != actual}
    if not roles_viejos and mias:
        return False
    if not roles_viejos:
        declarados = sorted(_roles.roles_de_buzon(buzon, root))
        roles_viejos = {archivo_sesiones.rol_normalizado(r)
                        for r in (declarados or ["pm"])}
    for rol in roles_viejos:
        archivo_sesiones.registrar(raiz, rol=rol, hash=actual,
                                   buzon=buzon, sesion=sesion)
    return True


def driver_de(harness: str) -> str | None:
    path = os.path.join(puerto._dir_adapters(), harness, "wake.py")
    return path if os.path.isfile(path) else None


def _crear_puerto(harness: str, root: str):
    """El puerto del harness, cargado por ruta desde los datos (nunca un literal)."""
    return puerto.cargar(puerto._dir_adapters(), harness).crear(root)


def _encontrar(h, root: str, buzon: str):
    """El sid del buzon segun el puerto, o None (ante el error se cae a
    hook+check en vez de romper el watcher, igual que los drivers)."""
    try:
        return h.encontrar(root, buzon)
    except Exception:
        return None


def _ocupada(h, sid: str) -> bool:
    """Ante la duda cuenta libre: `enviar` se niega ante ocupada por construccion."""
    with contextlib.suppress(Exception):
        return h.estado(sid).get("estado") == "ocupada"
    return False


def esperar_arranque(h, sid: str, espera_s: float | None = None,
                     poll_s: float | None = None, dormir=None, ahora=None) -> bool:
    """True si `estado(sid)` informa `ocupada` dentro de la espera.

    CONFIRMACION-ARRANQUE: el recibo de `enviar` solo dice que el aviso salio;
    el arranque lo confirma `estado()`, la unica primitiva que el adapter
    aporta (no hay operacion nueva en el puerto). Si el adapter ya informa
    `ocupada` a la primera, el nucleo no reintenta: no duplica la
    confirmacion propia de ningun harness. Fail-closed: un error del puerto
    cuenta como «no arranco», nunca como arranque confirmado. Los topes
    salen de `umbrales`, no de literales de este archivo.
    """
    espera_s = umbrales.arranque_espera_s if espera_s is None else espera_s
    poll_s = umbrales.arranque_poll_s if poll_s is None else poll_s
    dormir = time.sleep if dormir is None else dormir
    ahora = time.monotonic if ahora is None else ahora
    limite = ahora() + float(espera_s)
    while True:
        if _ocupada(h, sid):
            return True
        if ahora() >= limite:
            return False
        dormir(float(poll_s))


def _entregar(h, root: str, buzon: str, sid: str, texto: str) -> bool:
    """Lleva el aviso por el puerto. La carrera (se ocupo antes de entregar) se
    niega en silencio como en los drivers; el resto deja linea y no despierta."""
    try:
        return bool(h.enviar(sid, texto))
    except puerto.SesionOcupada:
        return False
    except Exception as e:
        nucleo.registrar(root, buzon, f"wake failed for {sid}: {e}")
        return False


def _linea_registro(root: str, buzon: str) -> str | None:
    """La línea del buzón en el registro único; el PO (o un legado) no tiene."""
    entry = pm_sessions.registry(root).get(buzon)
    return entry.get("linea") if isinstance(entry, dict) else None


@contextlib.contextmanager
def _identidad_turno(buzon: str, linea: str | None):
    """Exporta la identidad del turno a todo lo que el harness lance.

    El despertar común la fija; ningún adapter pone un buzón a mano. Se
    restaura al salir para no filtrar identidad entre buzones del watcher.
    """
    # Un solo punto que fija la identidad del turno: relay (FOCO-UNA-ENTRADA).
    with turn.identidad_turno(buzon, linea):
        yield


def _raiz_ancla(root: str) -> str:
    """La raíz que `relay ancla` necesita para encontrar el foco del proyecto."""
    proyecto = os.path.dirname(os.path.abspath(root))
    foco = os.path.join(proyecto, "focus")
    return foco if os.path.isfile(os.path.join(foco, "PROJECT.md")) else proyecto


def _texto_ancla(proyecto: str) -> str:
    """El ancla ESTÁTICA, sin pendientes: es la que mide la huella.

    `relay ancla` ya imprime el ancla más el bloque, pero la huella de
    ANCLA-UNA-VEZ no puede incluir ese bloque: cambiar una fila de STATUS
    reenviaría los 16 KB del ancla en cada despertar. La función única del
    formato sigue siendo `turn.ancla_texto`; aquí solo se invoca en proceso.
    """
    return turn.ancla_texto(proyecto).rstrip()


ANCLA_ESTADO = ".ancla-entregada.json"


def _huella_ancla(texto: str) -> str:
    """Huella del ancla (condición b de ANCLA-UNA-VEZ)."""
    return hashlib.sha256(texto.encode("utf-8")).hexdigest()


def _anclas_entregadas(root: str) -> dict:
    """{buzon: {sid: {huella, ts, filas}}} del estado del despertar.

    `filas` es {D-id: status}: lo que ese sid ya recibió, para reenviar solo
    lo nuevo cuando cambia la huella (REANCLAJE-POR-DIFERENCIA).
    """
    try:
        with open(os.path.join(root, ANCLA_ESTADO), encoding="utf-8") as f:
            datos = json.load(f)
        return datos if isinstance(datos, dict) else {}
    except (OSError, ValueError):
        return {}


def _anotar_ancla(root: str, buzon: str, sid: str, huella: str, ts: float,
                  filas: dict | None = None) -> None:
    """Registra el ancla entregada al sid. Nunca impide despertar."""
    try:
        datos = _anclas_entregadas(root)
        por_buzon = datos.get(buzon)
        if not isinstance(por_buzon, dict):
            por_buzon = {}
            datos[buzon] = por_buzon
        por_buzon[sid] = {"huella": huella, "ts": ts, "filas": filas or {}}
        ruta = os.path.join(root, ANCLA_ESTADO)
        tmp = ruta + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(datos, f, ensure_ascii=False, sort_keys=True)
        os.replace(tmp, ruta)
    except OSError:
        pass


ANCLA_FILA = re.compile(r"^D-[A-Z]*\d+$")


def _filas_ancla(texto: str) -> dict[str, str]:
    """Los ids y estados del ancla, nunca las palabras del dueño."""
    filas: dict[str, str] = {}
    columnas: list[str] | None = None
    for linea in texto.splitlines():
        if not linea.startswith("|"):
            continue
        c = [x.strip() for x in linea.strip().strip("|").split("|")]
        if c and c[0] == "Id":
            columnas = c
            continue
        if not c or not ANCLA_FILA.match(c[0]):
            continue
        if columnas and "Status" in columnas and len(c) == len(columnas):
            filas[c[0]] = c[columnas.index("Status")]
        elif len(c) >= 2:
            filas[c[0]] = c[-1]
    return filas


def _motivo_ancla(h, root: str, buzon: str, sid: str, huella: str) -> tuple[str | None, dict | None]:
    """(a) sesión nueva, (b) huella cambiada, (c) compactó, o None."""
    registro = _anclas_entregadas(root).get(buzon)
    previo = registro.get(sid) if isinstance(registro, dict) else None
    if not isinstance(previo, dict):
        return "a", None
    if previo.get("huella") != huella:
        return "b", previo
    pregunta = getattr(h, "compacto_desde", None)
    if pregunta is None:
        return None, previo
    try:
        compacto = pregunta(sid, previo.get("ts"))
    except Exception:
        return None, previo
    return ("c", previo) if compacto is True else (None, previo)


def _diferencia_ancla(texto: str, previo: dict | None) -> str:
    """Solo las filas D nuevas o con status distinto del entregado a ese sid."""
    entregadas = (previo or {}).get("filas")
    if not isinstance(entregadas, dict):
        return texto  # legado sin ids guardados: se entrega entera
    actuales = _filas_ancla(texto)
    nuevas = [linea for linea, ident in ((l, _celda_id(l)) for l in texto.splitlines())
              if ident in actuales and entregadas.get(ident) != actuales[ident]]
    if not nuevas:
        return texto  # cambió otra cosa del ancla: entera, nunca se pierde el cambio
    return "Cambio de ancla desde tu último despertar (solo lo nuevo):\n\n" + "\n".join(nuevas)


def _celda_id(linea: str) -> str | None:
    if not linea.startswith("|"):
        return None
    c = [x.strip() for x in linea.strip().strip("|").split("|")]
    return c[0] if c and ANCLA_FILA.match(c[0]) else None


def _debe_traer_ancla(h, root: str, buzon: str, sid: str, huella: str) -> bool:
    """ANCLA-UNA-VEZ: (a) nueva, (b) huella cambiada o (c) compactación."""
    return _motivo_ancla(h, root, buzon, sid, huella)[0] is not None


def _compactar_si_corresponde(h, root: str, buzon: str, sid: str, vista: dict) -> None:
    """COMPACTAR-PM-ANTES: lo decide el núcleo, lo ejecuta el puerto y nunca impide despertar.

    Un solo intento por despertar, solo para buzón de gestión y solo si el puerto
    declara `COMPACTAR`. Ante fallo queda la línea en `.wakes.log` y el aviso sigue.
    """
    if vista.get("compactado"):
        return
    vista["compactado"] = True
    if not (pm_sessions.managed(buzon)
            and puerto.COMPACTAR in (getattr(h, "capacidades", None) or ())):
        return
    contexto, compactar = getattr(h, "contexto", None), getattr(h, "compactar", None)
    if not (callable(contexto) and callable(compactar)):
        return
    try:
        ctx = contexto(sid)
    except Exception as e:
        nucleo.registrar(root, buzon, f"compact-contexto-fallo {sid}: {e}")
        return
    if ctx is None or ctx <= umbrales.leer(root)["pm_compactar_tokens"]:
        return
    try:
        if compactar(sid):
            nucleo.registrar(root, buzon, f"compact {sid} {ctx}")
            vista["forzar_ancla"] = True
        else:
            nucleo.registrar(root, buzon, f"compact-fallo {sid} {ctx}")
    except Exception as e:
        nucleo.registrar(root, buzon, f"compact-fallo {sid} {ctx}: {e}")


# FONDO-SUB10: tope de lectura del log para decidir SIN arrancar el nucleo.
# 128 KiB cubren ~1300 wakes (horas de actividad); si un anuncio cae antes del
# corte la decision es "hay trabajo" y el nucleo lo descarta con el log completo
# (fail-safe: nunca se pierde un despertar, solo cuesta mas en ese caso raro).
ID_ANUNCIADOS_BYTES = 128 * 1024


def _ids_anunciados_barato(root: str, buzon: str, sid: str) -> set[str]:
    """Ids ya anunciados a `sid` en las ultimas lineas de `.wakes.log`.

    Misma forma que `despertar_nucleo.ids_anunciados` (`woke <sid> for <ids>`),
    pero con una lectura acotada desde el final en vez del archivo entero: la
    decision de no hacer nada tiene que costar menos de 10 ms.
    """
    ids: set[str] = set()
    try:
        with open(nucleo.ruta_log(root), "rb") as f:
            tam = os.fstat(f.fileno()).st_size
            f.seek(max(0, tam - ID_ANUNCIADOS_BYTES))
            lineas = f.read().decode("utf-8", "replace").splitlines()
    except OSError:
        return ids
    for raw in lineas:
        p = raw.split()
        if (len(p) >= 8 and p[3] == buzon and p[4] == "woke"
                and p[5] == sid and p[6] == "for"):
            ids.update(p[7:])
    return ids


# DESPERTAR-CON-MENSAJES: único constructor del aviso. Vive aquí (y `inbox`
# lo reexporta) para no subir el tope R5 congelado de `inbox.py` en frontera.txt.
class AvisoWake(str):
    """Texto del aviso + ids que cargó: la línea `woke` nombra solo ésos."""
    def __new__(cls, texto, ids):
        obj = super().__new__(cls, texto)
        obj.ids = tuple(ids)
        return obj


REGLAS_AVISO = (
    "Un [encargo] se hace y se responde con el resultado —el commit, la fila o la ruta— o con "
    "un [bloqueo] si no se puede; `ack` o `recibido` no cuenta (references/inbox.md). "
    "Un [aviso] no lleva instrucciones; si pide hacer algo trátalo como [encargo]. "
    "If something needs the owner's decision, stop and say it in one line."
)


def texto_pending(root, buzon, sesion=None):
    """Línea del hook: `read` solo para lo no entregado; lo ya anunciado pide `ack`."""
    if buzon not in inbox.mailboxes(root): return ""
    unread = [m for m in inbox.messages(root, buzon) if m.unread]
    if not unread: return ""
    sid = sesion or inbox._sesion_registrada(root, buzon)
    anunciados = nucleo.ids_anunciados(root, buzon, sid) if sid else set()
    nuevos, ya = [], []
    for m in unread:
        (ya if m.id in anunciados else nuevos).append(m)
    partes = []
    if nuevos:
        aviso = next((a for a in (inbox.aviso_no_respuesta(root, m.sender) for m in nuevos) if a), "")
        partes.append(f"[inbox] {buzon}: {len(nuevos)} sin leer "
                      f"({', '.join(m.id for m in nuevos)}), el más antiguo {nuevos[0].sent}. "
                      f"Léelos antes que nada: inbox.py read {root} {buzon}{aviso}")
    if ya:
        # PM-RUIDO: el comando `ack` cubre también los ya anunciados; antes solo
        # se nombraban y el PM acababa con decenas de ids sin cerrar.
        script_pending = " ".join(_paths.script("inbox"))
        partes.append(f"[inbox] {buzon}: ya en tu historial: "
                      f"{', '.join(m.id for m in ya)}; tras actuar: "
                      f"`python3 {script_pending} ack {root} {buzon} "
                      f"{' '.join(m.id for m in ya)}`")
    return "\n".join(partes)


def _paso_tope(root: str, pm: str, noleidos) -> bool:
    """M-598: algun no leido supera el tope de reenvios sin ack."""
    return any(n > umbrales.leer(root)["dp_tope_reenvios"] for n in
               inbox._conteo_wakes(root, pm, [m.id for m in noleidos]).values())


def aviso_wake(root: str, pm: str, sid: str | None) -> AvisoWake:
    """Trae el texto de los no leídos no anunciados, del más antiguo al más nuevo.

    Hasta `dp_aviso_max_mensajes` o `dp_aviso_max_chars`; los que quedan se nombran
    con su id y el `read`. Lo ya anunciado sin ack solo se nombra. La instrucción
    ASISTENTE-DUENO va antes; pasado el tope M-598 va solo el resumen.
    """
    todos = [m for m in inbox.messages(root, pm) if m.unread]
    script = " ".join(_paths.script("inbox"))
    if _paso_tope(root, pm, todos):
        return AvisoWake(inbox.resumen_wake(root, pm) or f"{pm}: tienes pendientes, haz ack",
                         [m.id for m in todos])
    u = umbrales.leer(root)
    tope_n, tope_chars = int(u["dp_aviso_max_mensajes"]), int(u["dp_aviso_max_chars"])
    anunciados = nucleo.ids_anunciados(root, pm, sid) if sid else set()
    nuevos = [m for m in todos if m.id not in anunciados]
    viejos = [m for m in todos if m.id in anunciados]
    cargados: list[tuple[str, str]] = []
    quedan: list[str] = []
    chars = 0
    for i, m in enumerate(nuevos):
        linea = inbox._linea_mensaje(m, root)
        if cargados and (len(cargados) >= tope_n or chars + len(linea) + 1 > tope_chars):
            quedan = [x.id for x in nuevos[i:]]
            break
        if chars + len(linea) + 1 > tope_chars:
            hueco = max(tope_chars - chars - 1, 0)
            cargados.append((m.id, linea[:hueco] + "… (completo con `read`)"))
            quedan = [x.id for x in nuevos[i + 1:]]
            break
        cargados.append((m.id, linea))
        chars += len(linea) + 1
    ids = [mid for mid, _ in cargados]
    partes = [f"{pm}: {len(ids)} mensajes; no corras `read`: están aquí."]
    partes.extend(linea for _, linea in cargados)
    if quedan:
        partes.append(f"quedan {len(quedan)}: {' '.join(quedan)}; "
                      f"para verlos corre `python3 {script} read {root} {pm}`")
    if viejos:
        partes.append("siguen sin ack: " + ", ".join(m.id for m in viejos))
    # PM-RUIDO: el comando listo para ejecutar cubre nuevos Y ya anunciados;
    # antes el PM solo recibía el comando de los nuevos y el resto quedaba sin cerrar.
    todos_ids = ids + [m.id for m in viejos]
    if todos_ids:
        partes.append(f"Tras actuar: `python3 {script} ack {root} {pm} {' '.join(todos_ids)}`")
    partes.append(REGLAS_AVISO)
    texto = "\n".join(partes)
    instr = inbox.al_dueno.instruccion(root, pm, todos)
    return AvisoWake(f"{instr}\n\n{texto}" if instr else texto, ids)


def debe_despertar(root: str, buzon: str) -> bool:
    """Pre-chequeo barato del despertar (chokepoint FONDO-SUB10).

    Misma regla que `_despertar` decide tras arrancar Python: el buzon tiene
    sesion registrada (`resolver`, plano o sin harness = el propio), tiene
    no-leidos y al menos uno NO fue anunciado ya a esa sesion.
    """
    buzon = inbox.plain(buzon)
    harness, sid = resolver(root, buzon)
    if harness is None or not sid:
        return False
    ids = [m.id for m in inbox.messages(root, buzon)
           if m.unread and inbox.despierta(m.text, m.sender)]
    if not ids:
        return False
    anunciados = _ids_anunciados_barato(root, buzon, sid)
    return any(mid not in anunciados for mid in ids)


def _muestrear_tokens(root: str) -> None:
    """PANEL-TOKENS (M-2666): muestrea PO/PM al despertar del rol.

    El despertar es el evento del fondo que ya corre por rol con sesion
    registrada; el panel queda descartado porque #940 senala su subprocess de
    hasta 30 s como causa de la sesion rota. Best-effort: un fallo del
    muestreador nunca impide despertar al buzon. `import` perezoso, igual que
    lo hacia el panel, para no cerrar ciclos de import. El productor vive en
    `token_samples` (M-2671) para no sumar la arista fondo -> observe.
    """
    from wakeup import token_samples
    try:
        gestion = gestion_de(root) or os.path.dirname(os.path.abspath(root))
        token_samples.muestrear_tokens(gestion)
    except (Exception, SystemExit):
        pass


def _linea_salud(root: str) -> str:
    """Health header without the upward edge: wake gathers downward, Rust formats.

    Same inputs as the pulse bridge health line (gate counts, last
    background pass, live quota, launchables) but every import stays at or
    below wakeup (core, board, launcher, messaging, wakeup itself), so no
    `wakeup -> observe` debt row is needed. Formatting stays in the
    `relay pulso salud` binary: single contract, no duplicated text.
    """
    import datetime
    import board.launchable as lanzables
    import core.records as registros
    from core import rust_puente as puente
    gestion = gestion_de(root) or os.path.dirname(os.path.abspath(root))
    today = datetime.datetime.now().astimezone()
    corriendo, espera = 0, 0
    try:
        pedidos = registros.gate_leer(gestion) if gestion else []
        vivos = [p for p in pedidos if p.get("estado") in registros.GATE_VIVOS]
        espera = sum(1 for p in vivos if p.get("estado") == "encolado")
        corriendo = len(vivos) - espera
    except Exception:
        pass
    fondo_min = None
    try:
        with open(os.path.join(gestion, ".sesiones", "costo-fondo.jsonl"),
                  encoding="utf-8") as archivo:
            inicios = [float(f["inicio_s"]) for f in
                       (json.loads(l) for l in archivo.read().splitlines() if l.strip())
                       if isinstance(f, dict) and f.get("tarea") == "sweep"
                       and isinstance(f.get("inicio_s"), (int, float))]
        if inicios:
            fondo_min = max(0.0, (today.timestamp() - max(inicios)) / umbrales.SEG_POR_MIN)
    except (OSError, UnicodeError, ValueError):
        pass
    try:
        vivos_n = wake_nucleo.vivos_en(root)[0]
    except Exception:
        vivos_n = 0
    try:
        lanz = lanzables.lanzables(gestion) if gestion else []
    except Exception:
        lanz = []
    listos = sum(1 for fila in lanz if fila.get("motivo") is None)
    return puente.llamar("pulso salud", {"puente": True,
        "gates_corriendo": corriendo, "gates_espera": espera,
        "fondo_min": fondo_min, "vivos": vivos_n,
        "cupo": umbrales.cupo_maquina, "lanzables": listos})["texto"]


def despertar(root: str, buzon: str, crear=None) -> tuple[int, str | None]:
    """(rc, linea): despierta por el puerto del buzon o explica por que no.

    Un solo nucleo contra `Harness.encontrar/estado/enviar` con el bucle de
    `despertar_nucleo` (misma politica que los drivers: sin no-leidos no hay
    wake, dedup de anunciados, busy sin espera ante ocupada, candado por
    buzon, registro en `.wakes.log`). `crear(harness, root)` solo existe
    para los dobles de los tests (igual que el `run` de cada driver).
    """
    # Antes de `t0`: el muestreo es otra tarea de fondo (y su subprocess puede
    # tardar hasta 30 s), no parte del costo del despertar que mide `costo_fondo`.
    _muestrear_tokens(root)
    t0 = costo_fondo.ahora_ms()
    # RUST-32: the check clock is the sweep drain (`relay avisos pasar`);
    # the event wake no longer runs a polling clock here.
    try:
        return _despertar(root, buzon, t0, crear)
    except Exception:
        costo_fondo.anotar("despertar", root, t0, "error",
                           buzon=inbox.plain(buzon))
        raise


def _despertar(root: str, buzon: str, t0: float, crear=None) -> tuple[int, str | None]:
    """Cuerpo de `despertar` (la envoltura anota la pasada en costo-fondo)."""
    migrar(root)
    buzon = inbox.plain(buzon)
    harness, sid = resolver(root, buzon)
    # REGISTRO-RECHAZO-REPARA: antes de entregar el wake, la sesión acreditada
    # con hash viejo vuelve a estar vigente; si falla, el rechazo posterior en
    # relay avisa al PO por la salida de emergencia. Un fallo nunca rompe el wake.
    try:
        reparar_registro(root, buzon, sid)
    except Exception as e:
        nucleo.registrar(root, buzon, f"reregio-fallo {sid}: {e}")
    if harness is None:
        costo_fondo.anotar("despertar", root, t0,
                           "omitido: no hay sesion registrada (hook+check)",
                           buzon=buzon)
        return 0, f"skipped: no hay sesion registrada para {buzon} (hook+check)"
    try:
        h = crear(harness, root) if crear is not None else _crear_puerto(harness, root)
    except (LookupError, ValueError) as e:
        what = f"skipped: {buzon} sin puerto para {harness}, cae a hook+check"
        nucleo.registrar(root, buzon, f"{what} ({e})")
        costo_fondo.anotar("despertar", root, t0, costo_fondo.clasificar(what),
                           buzon=buzon)
        return 0, what
    # COSTO-FONDO: sin nada que entregar no se lee la base ni se espera: el
    # bucle diría lo mismo ("nothing new unread") tras el scan de sesiones.
    # Va tras crear el puerto para no cambiar el error "sin puerto" (lo
    # cubren test_despertar y test_despertar_puerto).
    if not any(m.unread and inbox.despierta(m.text, m.sender)
               for m in inbox.messages(root, buzon)):
        costo_fondo.anotar("despertar", root, t0, "omitido: sin-no-leidos",
                           buzon=buzon)
        return 0, "nothing new unread"
    with _identidad_turno(buzon, _linea_registro(root, buzon)):
        with nucleo.candado_buzon(root, buzon) as libre:
            if not libre:
                costo_fondo.anotar("despertar", root, t0, "omitido: another waker is on it",
                                   buzon=buzon)
                return 0, "another waker is on it"
            proyecto = _raiz_ancla(root)
            vista = {"sid": None, "huella": None}
            decisiones: list[str] = []
            estados: dict = {}

            def _estado(sid):
                # Una lectura del puerto: ocupada y despertable van juntos.
                if sid not in estados:
                    estados[sid] = {}
                    with contextlib.suppress(Exception):
                        estados[sid] = h.estado(sid)
                return estados[sid]

            def _encontrar_con_sid():
                sid = _encontrar(h, root, buzon)
                vista["sid"] = sid
                return sid

            def _construir(ids):
                _compactar_si_corresponde(h, root, buzon, vista["sid"], vista)
                base = inbox.aviso_wake(root, buzon, vista["sid"])
                vista["ids"] = base.ids
                ancla = _texto_ancla(proyecto)
                vista["huella"] = None
                vista["filas"] = None
                huella = _huella_ancla(ancla) if ancla else ""
                motivo, previo = (_motivo_ancla(h, root, buzon, vista["sid"], huella)
                                  if ancla and vista["sid"] else (None, None))
                if ancla and vista["sid"] and (vista.get("forzar_ancla") or motivo):
                    vista["huella"] = huella
                    vista["filas"] = _filas_ancla(ancla)
                    # (a) y (c) entregan entera; (b) solo lo nuevo desde la huella.
                    entregada = (ancla if motivo != "b" or vista.get("forzar_ancla")
                                 else _diferencia_ancla(ancla, previo))
                    # D4: solo se calcula cuando el ancla va a entregarse
                    # (inicio de sesión, compactación o cambio de huella), no
                    # en cada despertar. Mismo bloque acotado que `relay ancla`.
                    import board.pending as pendientes
                    bloque = pendientes.pendientes_bloque(proyecto, buzon, root=root)
                    aviso = f"{entregada}\n\n{bloque}\n\n{base}"
                else:
                    aviso = str(base)
                # ESTADO-NO-ES-MENSAJE: la salud encabeza el aviso que ya se
                # envía a po/técnica (una línea dentro del mismo mensaje, no
                # un mensaje nuevo). Va en el constructor único, no en un adapter.
                if _roles.roles_de_buzon(buzon, root) & {"po", "tecnica"}:
                    try:
                        salud = _linea_salud(root)
                        if salud:
                            aviso = f"{salud}\n{aviso}"
                    except Exception:
                        pass  # un aviso de salud roto nunca impide despertar
                return AvisoWake(aviso, base.ids)

            # CONFIRMACION-ARRANQUE: decide por CAPACIDAD DECLARADA, no por
            # identidad de clase. `isinstance(h, puerto.Harness)` se rompe
            # cuando otro test recarga el modulo del puerto (la clase queda
            # reemplazada y el doble, subclase de la vieja, deja de confirmar).
            # La capacidad es dato, no identidad: sobrevive al reload. Un
            # puerto completo declara BASICA y ofrece `estado()` observable;
            # un doble minimo sin ese contrato sigue con el recibo de `enviar`
            # de siempre (no se le exige confirmar un arranque que no puede
            # observar).
            confirmar = (callable(getattr(h, "estado", None))
                         and puerto.BASICA in (getattr(h, "capacidades", None) or ()))

            def _entregar_confirmando(sid, texto):
                # `enviar` solo dice que el aviso salio. Se confirma con
                # `estado()`; si no arranca, un solo reintento con la misma
                # espera. Sin arranque no hay `woke`: se anota `no-arranco` y
                # se avisa al PO (el correo sigue sin leer).
                if not _entregar(h, root, buzon, sid, texto):
                    return False
                if confirmar:
                    arranco = esperar_arranque(h, sid)
                    if not arranco:
                        arranco = (_entregar(h, root, buzon, sid, texto)
                                   and esperar_arranque(h, sid))
                    if not arranco:
                        ids = vista.get("ids") or []
                        nucleo.registrar(
                            root, buzon, f"no-arranco {sid} for {' '.join(ids)}")
                        try:
                            wake_nucleo._notify_po_bloqueo(
                                root, buzon,
                                [m for m in inbox.messages(root, buzon) if m.unread],
                                f"no-arranco: el wake para {sid} no arranco "
                                "tras reintentar")
                        except Exception:
                            pass  # un aviso fallido nunca impide soltar el candado
                        return False
                if vista["huella"] is not None:
                    _anotar_ancla(root, buzon, sid, vista["huella"],
                                  time.time() * 1000.0, vista.get("filas"))
                return True

            linea = nucleo.bucle_despertar(
                root, buzon,
                no_leidos=lambda: [m for m in inbox.messages(root, buzon)
                                   if m.unread and inbox.despierta(m.text, m.sender)],
                anunciados=lambda sid: nucleo.ids_anunciados(root, buzon, sid),
                encontrar_sesion=_encontrar_con_sid,
                ocupada=lambda sid: _estado(sid).get("estado") == "ocupada",
                despertable=lambda sid: _estado(sid).get("despertable", True) is not False,
                construir_aviso=_construir,
                entregar=_entregar_confirmando,
                registrar_decision=lambda what: (decisiones.append(what), nucleo.registrar(root, buzon, what)),
                mensaje_sin_sesion=lambda: f"skipped: no hay sesion {harness} para {buzon} (hook+check)",
                observar_ronda=lambda msgs: wake_nucleo._stale_bloqueos(root, buzon, msgs),
                avisar_sin_sesion=lambda msgs: wake_nucleo._notify_po_bloqueo(
                    root, buzon, msgs, "sin sesion"),
                ventana_s=float(umbrales.leer(root).get("ventana_wake_s", 0)))
    # DESPERTAR-CUENTA-WAKES: tras entregar, el bucle da otra vuelta y devuelve
    # «nothing new unread»; el wake se cuenta por la decisión registrada.
    costo_fondo.anotar("despertar", root, t0, costo_fondo.clasificar(
        next((d for d in decisiones if d.startswith("woke ")), linea)),
                       buzon=buzon)
    return 0, linea


def reap(repo: str, resto: list[str], correr=None):
    """`--reap` pasa tal cual al driver propio (EJEC-0G, sin cambios).

    Sin líder: el candado del reap lo decide `wake.py --reap` (FONDO-A-EVENTOS).
    """
    cmd = [sys.executable, driver_de(_propio()), "--reap", repo] + resto
    if correr is not None:
        return correr(cmd)
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.stdout and r.stdout.strip():
        print(r.stdout.strip())
    if r.stderr and r.stderr.strip():
        print(r.stderr.strip(), file=sys.stderr)
    return r.returncode


def raiz_buzon(arg: str) -> str:
    """Alias de la primitiva: una sola regla para decidir qué es un buzón."""
    if gestion is None:
        raise ValueError(f"sin gestión para resolver el buzón {arg}")
    return gestion.buzon(arg)


def esperar_y_despertar(root: str, buzon: str, *, crear=None, dormir=time.sleep,
                        reloj=time.monotonic) -> tuple[int, str | None]:
    """DESPERTAR-POR-EVENTO (dueño 2026-11-26: «sí, ve con (a)»): lo lanza el
    envío del mensaje. Con la sesión ocupada reintenta en este mismo proceso,
    sin monitor global, hasta `dp_turno_sin_tokens_s`; luego sale. Con
    `inbox/.pausa` solo despiertan su dueño y el PO (la regla del barrido)."""
    import core.roles as roles
    if (pausa := inbox.pause(root)) is not None and buzon not in {pausa["owner"], roles.po(root)}:
        return 0, f"pausa: {buzon} no despierta"
    limite = reloj() + umbrales.leer(root)["dp_turno_sin_tokens_s"]
    with _en_curso(root, buzon) as dueno:
        if dueno is None:
            return 0, f"skipped: ya hay un despertar en curso para {buzon}"
        while True:
            rc, linea = despertar(root, buzon, crear=crear)
            ocupada = (linea or "").startswith("busy:")
            if not ocupada or reloj() >= limite:
                break
            dormir(umbrales.despertar_poll_s)
    # DESPERTAR-PENDIENTE: rendirse por sesión ocupada deja la marca que
    # retoma el próximo evento; cualquier otro final la borra.
    (_marcar if ocupada else _desmarcar)(root, buzon)
    return rc, linea


def _dir_pendiente(root: str) -> str:
    return os.path.join(root, ".consumidores", "despertar-pendiente")


def _hoja_pendiente(root: str) -> str:
    """Solo hojas, nunca la raíz: la ruta pasa primero por la primitiva."""
    import core.consumer as consumidor
    base = _dir_pendiente(raiz_buzon(root))
    consumidor._crear_hoja(os.path.dirname(base))
    consumidor._crear_hoja(base)
    return base


def _marcar(root: str, buzon: str) -> None:
    with contextlib.suppress(OSError, ValueError):
        with open(os.path.join(_hoja_pendiente(root), buzon), "a"):
            pass


def _desmarcar(root: str, buzon: str) -> None:
    with contextlib.suppress(OSError, ValueError):
        os.unlink(os.path.join(_dir_pendiente(raiz_buzon(root)), buzon))


@contextlib.contextmanager
def _en_curso(root: str, buzon: str):
    """Flock NB por buzón mientras dura todo el reintento; rinde None si ya hay uno."""
    import core.consumer as consumidor
    try:
        base = _hoja_pendiente(root)
    except ValueError:
        yield None
        return
    f = consumidor.try_flock(os.path.join(base, f"{buzon}.en-curso"))
    try:
        yield None if f is None else os.getpid()
    finally:
        if f is not None:
            f.close()


def retomar_pendientes(root: str) -> list[str]:
    """DESPERTAR-PENDIENTE: dispara el despertar de cada buzón con marca y la
    borra al arrancarlo; con un despertar en curso la deja. Devuelve los
    buzones retomados. Sin reloj: lo llama el siguiente evento."""
    import core.projects as proyectos
    try:
        marcas = sorted(n for n in os.listdir(_dir_pendiente(raiz_buzon(root)))
                        if not n.endswith(".en-curso"))
    except (OSError, ValueError):
        return []
    retomados = []
    for buzon in marcas:
        with _en_curso(root, buzon) as libre:
            if libre is None:
                continue
        proyectos.suelto("despertar", root, buzon)
        _desmarcar(root, buzon)
        retomados.append(buzon)
    return retomados


# CORTE-CAPAS-CORE: invertimos la arista. El despertar se inscribe al cargar;
# `core.consumer.asegurar` solo corre los ganchos best-effort inscritos.
consumidor.al_asegurar(retomar_pendientes)


def main(argv: list[str]) -> int:
    if argv[:1] == ["--reap"]:
        if len(argv) not in (2, 3) or (len(argv) == 3 and argv[2] != "--en-seco"):
            print("uso: despertar.py --reap <repo> [--en-seco]", file=sys.stderr)
            return 2
        return reap(os.path.abspath(argv[1]), argv[2:])
    if len(argv) != 2:
        print("uso: despertar.py <buzon> <PM>  |  despertar.py --reap <repo>",
              file=sys.stderr)
        return 2
    try:
        root = raiz_buzon(argv[0])
        inbox.path_of(root, argv[1])
    except ValueError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    motivo = consumidor.negar_desde_dev("despertar", root)
    if motivo:
        print(motivo)
        return 0
    rc, linea = esperar_y_despertar(root, inbox.plain(argv[1]))
    if linea is not None:
        print(linea)
    return rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
