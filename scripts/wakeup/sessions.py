"""Identidad persistente de las sesiones principales de Agent Relay.

Registro unico (EJEC-0H): buzon -> {harness, id} en `.pm-sessions.json`.
El propio escribe aqui con su harness; otros harnesses por `registrar`.
Plano o sin harness (legado) se lee como el propio.
"""
from contextlib import contextmanager
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import uuid

import gestion
import roles
import umbrales
from core.records import REGISTRO_SESIONES, sesiones  # CORTE-CAPAS-MAILBOX: capa 0

# PM-SESION-ROTA: tope de contexto acumulado por sesión de PM. Se lee de
# `[topes].pm_rotar_tokens` si la instalación lo declara; sin clave rige 150 M.
TOPE_CONTEXTO_PM = 150_000_000


def tope_contexto_pm(root: str) -> int:
    valor = umbrales.leer(root).get("pm_rotar_tokens", TOPE_CONTEXTO_PM)
    return valor if isinstance(valor, int) and not isinstance(valor, bool) and valor > 0 \
        else TOPE_CONTEXTO_PM


def _anotar_relevo(root: str, pm: str, old: str, new: str) -> None:
    """El relevo deja en `.wakes.log` el ID anterior y el nuevo (SESION-RELEVADA):
    es la trazabilidad de qué sesión quedó vigente. Importación tardía: este
    módulo lo usa el driver propio y `despertar_nucleo` es solo stdlib."""
    import despertar_nucleo
    despertar_nucleo.registrar(root, pm, f"relevo {old} -> {new}")


REGISTRY = REGISTRO_SESIONES


def _propio():
    """Harness declarado en la config, importado tarde para no cerrar ciclos."""
    from dw.nucleo import lanzar_modulo
    lanzar = lanzar_modulo()
    return lanzar.propio()

_TABLA = None

def _tabla_sesiones():
    """Tabla declarada por las MARCAS del puerto del harness propio."""
    global _TABLA
    if _TABLA is None:
        import harness as puerto
        from dw.nucleo import ADAPTERS
        _TABLA = next((str(m) for m in getattr(puerto.cargar(ADAPTERS, _propio()), "MARCAS", ())
                       if re.fullmatch(r"session_[a-z0-9_]+", str(m))), None)
        if not _TABLA: raise ValueError("sin tabla de sesiones declarada por el puerto")
    return _TABLA

def managed(pm: str) -> bool:
    """¿ Este buzón tiene sesión gestionada? La regla vive en `roles.py`.

    Incluye los buzones declarados para roles con sesión (`po`, `tecnica`),
    no solo al PO y las líneas `PM-`: un buzón técnico propio se despierta
    sin convertirse en PM (no lanza ni recibe tickets).
    """
    return roles.es_buzon_gestionado(pm)


registry = sesiones  # CORTE-CAPAS-MAILBOX: única definición, en core.records


@contextmanager
def locked(root: str):
    root = gestion.buzon(root)  # nunca abre un lock fuera del buzón
    with open(Path(root, ".pm-sessions.lock"), "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def save(root: str, records: dict) -> None:
    with tempfile.NamedTemporaryFile(mode="w", dir=root, delete=False, encoding="utf-8") as file:
        try:
            json.dump(records, file, ensure_ascii=False, indent=2, sort_keys=True)
            file.write("\n")
            file.flush()
            os.fsync(file.fileno())
            os.replace(file.name, Path(root, REGISTRY))
        finally:
            Path(file.name).unlink(missing_ok=True)


def home(directory, root: str) -> bool:
    """La sesión de un PM vive en el checkout principal de la app, donde el dueño la ve.

    El checkout principal tiene una carpeta .git y declara su gestión (.scrum.toml o
    SCRUM_GESTION) apuntando a este buzón. La carpeta de gestión no declara nada: un PM
    nacido ahí (PM-nucleo en portafolio-gestion, 2026-11-13) no aparece en la lista de
    sesiones del proyecto, y sus subagentes heredan el mismo directorio.
    """
    if not directory or not os.path.isdir(os.path.join(directory, ".git")):
        return False
    if gestion.declarada(directory) is None:
        return False
    return os.path.realpath(gestion.inbox_root(directory)) == os.path.realpath(root)


def exists(db, sid: str) -> bool:
    return db.execute(f"select 1 from {_tabla_sesiones()} where id = ? and parent_id is null "
                      "and time_archived is null", (sid,)).fetchone() is not None


def eligible(db, root: str, sid: str) -> bool:
    row = db.execute(f"select directory from {_tabla_sesiones()} where id = ? and parent_id is null "
                     "and time_archived is null", (sid,)).fetchone()
    return row is not None and home(row[0], root)


def current(db, root: str, pm: str) -> str | None:
    entry = registry(root).get(pm, {})
    sid = entry.get("id")
    return sid if sid and not entry.get("creating") and eligible(db, root, sid) else None


def sesion(root: str, pm: str, harness: str) -> str | None:
    """Id de la sesion del buzon en ese harness, o None (chokepoint EJEC-0H).

    Plano o sin harness = el propio.
    """
    entry = registry(root).get(pm)
    if isinstance(entry, str):
        return entry if harness == _propio() and entry else None
    if (not isinstance(entry, dict) or entry.get("creating")
            or entry.get("harness", _propio()) != harness):
        return None
    return entry.get("id") or None


def api(binary, operation, sid=None, data=None, params=None):
    args = [binary, "api", operation]
    if sid is not None:
        args += ["--param", f"sessionID={sid}"]
    for clave, valor in (params or {}).items():
        args += ["--param", f"{clave}={valor}"]
    if data is not None:
        args += ["--data", json.dumps(data, ensure_ascii=False)]
    result = subprocess.run(args, capture_output=True, text=True, timeout=30)
    if result.returncode:
        raise RuntimeError(f"{operation}: {result.stderr.strip() or result.returncode}")
    # M-2445 (HARNESS-MATRIZ-F2): `session.interrupt` responde éxito sin el
    # campo `data`. Indexarlo levantaba KeyError('data') y convertía un éxito
    # en fallo; las operaciones sin payload devuelven None.
    return json.loads(result.stdout).get("data")


def configure(db, root, pm, *, create, candidates, busy, adopt=None, replace=None):
    if not managed(pm):
        raise ValueError("usa el buzón PO o PM-<línea>")
    with locked(root):
        records = registry(root)
        entry = records.get(pm, {})
        previous = entry.get("id")
        if replace is not None:
            if replace not in (previous, entry.get("replaces")):
                raise ValueError(f"el ID actual es {previous or 'ninguno'}, no {replace}")
            if exists(db, replace) and busy(db, replace):
                raise ValueError(f"la sesión {replace} todavía está ocupada")
        elif previous and not entry.get("creating"):
            if adopt is not None and adopt != previous:
                raise ValueError(f"{pm} ya tiene {previous}. Para cambiarlo usa --reemplazar {previous}")
            if not eligible(db, root, previous):
                raise ValueError(f"{pm} apunta a {previous}, que ya no está disponible o no vive en el "
                                 f"checkout principal. "
                                 f"Usa --reemplazar {previous} con el nuevo ID")
            return previous

        if adopt is not None:
            if not re.fullmatch(r"ses[\w-]+", adopt) or adopt not in candidates(db, root, pm):
                raise ValueError(f"{adopt} no acredita una lectura del buzón {pm}")
            if not eligible(db, root, adopt):
                raise ValueError(f"{adopt} no vive en el checkout principal de la app (o está "
                                 f"archivada): crea una nueva con --repo <checkout principal>")
            if any(box != pm and record["id"] == adopt for box, record in records.items()):
                raise ValueError(f"{adopt} ya está registrado para otro buzón")
            if entry.get("creating") and previous != adopt and replace is None:
                raise ValueError(f"hay un alta pendiente para {previous}. Usa --reemplazar {previous}")
            sid = adopt
        else:
            if not previous and (readers := [s for s in candidates(db, root, pm) if eligible(db, root, s)]):
                raise ValueError("hay sesiones existentes. Usa --adoptar con el ID verificado: "
                                 + " ".join(readers))
            retry = entry.get("creating") and (replace is None or entry.get("replaces") == replace)
            sid = previous if retry else "ses_" + uuid.uuid4().hex
            records[pm] = {"id": sid, "harness": _propio(), "creating": True,
                           "replaces": replace or entry.get("replaces")}
            save(root, records)
            if not eligible(db, root, sid):
                create(sid, pm)
            if not eligible(db, root, sid):
                raise RuntimeError(f"alta pendiente para {sid}. Repite el mismo comando para verificarla")
        records[pm] = {"id": sid, "harness": _propio()}
        save(root, records)
        if replace is not None:
            _anotar_relevo(root, pm, replace, sid)
        return sid


def rotar_pm(root, pm, sid, cache, *, db, crear, candidates, busy, estado,
             despertar=None, tope=None) -> str | None:
    """PM-SESION-ROTA: renueva la sesión de un PM sobre el tope, solo si es segura.

    Fail-closed: sin muestra de tokens, sin observación de idle, con turno en
    curso o con un despertar pendiente no se rota. El relevo lo hace
    `configure(replace=sid)`, que anota `relevo vieja -> nueva`; aquí solo se
    decide, se registra `pm-rotado` y se entrega el correo a la sesión nueva.
    Devuelve el ID nuevo o None (sin rotación).
    """
    # Solo PMs con sesión gestionada: nunca el PO ni una sesión interactiva.
    if not (managed(pm) and roles.es_pm(pm, root) and pm != roles.po(root)):
        return None
    if not isinstance(cache, int) or isinstance(cache, bool):
        return None
    if cache < (tope if tope is not None else tope_contexto_pm(root)):
        return None
    try:
        if current(db, root, pm) != sid:
            return None
        vista = estado(sid)
        if (not isinstance(vista, dict)
                or vista.get("estado") not in ("inactiva", "idle")
                or vista.get("despertable") is False
                or busy(db, sid)):
            return None
    except Exception:
        return None
    # DESPERTAR-PENDIENTE: un wake que rendió por ocupada aún debe retomarse
    # en la sesión vieja; rotar aquí le quitaría el correo sin entregar.
    if os.path.exists(os.path.join(root, ".consumidores", "despertar-pendiente", pm)):
        return None
    try:
        nueva = configure(db, root, pm, create=crear, candidates=candidates,
                          busy=busy, replace=sid)
    except (ValueError, RuntimeError, OSError):
        return None
    import despertar_nucleo
    despertar_nucleo.registrar(root, pm, f"pm-rotado {sid} -> {nueva} cache={cache}")
    if callable(despertar):
        try:
            despertar(root, pm)
        except Exception as e:
            despertar_nucleo.registrar(root, pm, f"pm-rotado-sin-wake {nueva}: {e}")
    return nueva
