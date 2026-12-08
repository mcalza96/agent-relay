"""ESTRUCTURA-CORTE-INBOX: cola de lanzamiento, recibos y pedido abierto."""
from __future__ import annotations

import datetime
import glob
import json
import os
import re
import subprocess

import core.projects as proyectos
from core import rust_puente
from core.paths import queue_dir  # COLA-RUTA-EN-CORE
from core.records import (FINAL, launch_records,
                          line as leer_linea, recibos as leer_recibos)  # CORTE-CAPAS-MAILBOX
from core import records as core_records
from worktree.freeze import exigir_descongelado
from messaging.store import (launch_lock_unico as launch_lock, escribir_estado,
                                 crear_dir_estado, borrar_estado)  # RUST-25: único escritor
import board.launchable as lanzables
from board.launchable import _linea_ticket, _deps_fila, exigir_sesion_pm
from messaging.store import FMT, NAME, now, gestion_de

try:
    import core.config as gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore


# --- Puerto de harness (RUST-31): mudado desde `messaging.identity`
# (borrado). Descubre adapters por datos, no por nombre escrito. Ante error
# de un puerto se sigue: el diagnóstico nunca rompe el buzón.
_PUERTOS: list | None = None


def _puertos() -> list:
    global _PUERTOS
    if _PUERTOS is None:
        import harness as puerto; _PUERTOS = puerto.puertos()
    return list(_PUERTOS)


def sesiones_puerto(root: str) -> list[dict]:
    sesiones: list[dict] = []
    for mod in _puertos():
        try: sesiones.extend(mod.crear(root).sesiones(root) or [])
        except Exception: continue
    return sesiones


def turno_puerto(root: str, sid: str) -> dict:
    for mod in _puertos():
        try: turno = mod.crear(root).ultimo_turno(sid)
        except Exception: continue
        if isinstance(turno, dict): return turno
    return {}


def contexto_reclamo_puerto(root: str, sid: str) -> dict | None:
    """Read-claim context from the first port offering it, else None.

    Bounded when the harness serves `_contexto_reclamo` (raw rows: only
    reads and sends leave its base); without it the caller falls back to
    the full turno, unchanged."""
    for mod in _puertos():
        try: h = mod.crear(root)
        except Exception: continue
        fn = getattr(h, "_contexto_reclamo", None)
        if fn is None:
            continue
        try: ctx = fn(sid)
        except Exception: continue
        if isinstance(ctx, dict) and ctx:
            return ctx
    return None


def estado_puerto(root: str, sid: str) -> str | None:
    for mod in _puertos():
        try: est = mod.crear(root).estado(sid)
        except Exception: continue
        if isinstance(est, dict) and est.get("estado") in ("ocupada", "inactiva", "muerta"):
            return est["estado"]
    return None


def ms_de(valor) -> float | None:
    """Cuando del puerto (ISO o ms) a ms desde época; None si no se lee."""
    if isinstance(valor, (int, float)) and not isinstance(valor, bool):
        return float(valor)
    if not isinstance(valor, str) or not valor:
        return None
    try:
        return datetime.datetime.fromisoformat(valor.replace("Z", "+00:00")).timestamp() * 1000
    except ValueError:
        return None


def pending(root: str, buzon: str | None = None, sesion: str | None = None) -> str:
    """Línea del hook (implementación en `despertar.py`, su núcleo)."""
    import wakeup.wake as despertar  # diferido: despertar importa inbox
    return despertar.texto_pending(root, buzon, sesion)


def age_hours(sent: str, today: datetime.datetime) -> float | None:
    try: return (today - datetime.datetime.strptime(sent, FMT)).total_seconds() / 3600
    except ValueError: return None


def _infer_expected(ticket: str, prompt: str) -> str | None:
    """artefacto esperado (reporte/ruta) inferido del ticket/prompt, sin bloquear."""
    if not ticket or ticket == "CAL-?":
        return None
    try:
        pp = os.path.abspath(prompt) if prompt else ""
        m = re.search(r"/(epic-[^/]+)/", pp)
        return os.path.join(m.group(1), "reports", f"{ticket}.md") if m else None
    except Exception: return None


def write_request(path: str, data: dict) -> None:
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump({k: v for k, v in data.items() if not k.startswith("_")}, f, ensure_ascii=False)
    os.replace(tmp, path)


def devs_procesados(root: str) -> set[str]:
    """Devs que reap_finished ya procesó (el `.aviso-dev` de la cola): el registro que evita avisar
    dos veces y el único que autoriza borrar su sesión, así que también dice que ya no corren."""
    try:
        with open(os.path.join(queue_dir(root), ".aviso-dev"), encoding="utf-8") as f:
            return {line.strip() for line in f if line.strip()}
    except FileNotFoundError:
        return set()


def status_recibo(root: str, pedido_id: str) -> str | None:
    """`status` del recibo; None sin recibo legible (lector único)."""
    return next((d.get("status") for pid, d, _ in leer_recibos(root) if pid == pedido_id), None)


def pedido_abierto(root: str, ticket: str, *, retry: bool = False,
                   registros: list[dict] | None = None) -> str | None:
    """Id del primer pedido abierto de `ticket` (puente a `relay lanzables`).

    Lo decide el binario (`cola.pedido_abierto`, puro sobre entradas con el
    estado ya resuelto); aquí solo se juntan esas entradas, se llama y se
    deserializa la salida (patrón `messaging/mailbox.py::_notice`). `--retry`
    pre-filtra los `.json.blocked`, pero un `.json` o `.json.claim` vivo sigue
    frenando. `registros` es la lectura ya hecha del log.
    """
    from messaging import store as motor  # perezoso: el estado lo deriva el motor
    qdir = queue_dir(root)
    # RETRY-BLOQUEADO: el sufijo se filtra antes de decidir; el binario no
    # necesita una rama nueva para distinguir por qué se reintentó.
    patrones = ("*.json", "*.json.claim") if retry else ("*.json", "*.json.claim", "*.json.blocked")
    cola = []
    for patron in patrones:
        for p in sorted(glob.glob(os.path.join(qdir, patron))):
            try:
                with open(p, encoding="utf-8") as f: datos = json.load(f)
            except (OSError, ValueError): continue
            if datos.get("ticket") == ticket:
                cola.append({"id": datos.get("id") or os.path.basename(p).split(".json")[0],
                             "ticket": ticket,
                             "estado": motor.estado_recibo(root, datos)})
    resueltos = [{"id": e.get("id"), "ticket": ticket,
                  "estado": motor.estado_recibo(root, e)}
                 for e in (registros if registros is not None
                           else core_records.launch_records(root))
                 if e.get("ticket") == ticket]
    return rust_puente.llamar(
        "lanzables",
        {"op": "cola.pedido_abierto", "cola": cola, "registros": resueltos,
         "ticket": ticket, "retry": bool(retry)},
    ).get("id")


def _bloqueados_de(root: str, ticket: str) -> list[str]:
    """Ids de los `.json.blocked` del ticket, leídos bajo el candado del llamador."""
    ids = []
    for p in sorted(glob.glob(os.path.join(queue_dir(root), "*.json.blocked"))):
        try:
            with open(p, encoding="utf-8") as f: datos = json.load(f)
        except (OSError, ValueError): continue
        if datos.get("ticket") == ticket:
            pid = datos.get("id") or os.path.basename(p).split(".json")[0]
            if pid: ids.append(pid)
    return ids


def _superseder_bloqueado(root: str, pid: str, nuevo: str) -> None:
    """Pasa un `.blocked` a terminal con el único escritor de recibos del motor.

    `proyectar_recibo` toma el mismo `launch_lock` (no es anidable): los ids ya se
    decidieron bajo el candado de `lanzar` y se marcan apenas se suelta, sin
    introducir un segundo escritor de `status`.
    """
    from messaging import store as tienda
    from worktree.state import receipt

    ruta_recibo = receipt(root, pid)
    actual = None
    if ruta_recibo.exists():
        try: actual = json.loads(ruta_recibo.read_text(encoding="utf-8")).get("status")
        except (OSError, ValueError): actual = None
    if actual in FINAL:
        # BLOQUEO-RANCIO: el recibo ya es terminal; se retira el `.blocked` sin proyectar.
        try: borrar_estado(os.path.join(queue_dir(root), f"{pid}.json.blocked"))
        except OSError: pass
        return
    if actual == "en_gate":
        tienda.proyectar_recibo(root, pid, "sin_entrega")  # sin tabla: el puente persiste; el rastro en dos pasos se conserva
    elif actual is None:
        tienda.proyectar_recibo(root, pid, "encolado")  # materializa el vuelo sin recibo
    tienda.proyectar_recibo(root, pid, "superseded", superseded_by=nuevo)


def _review_pending(root: str, entry: dict, db_path: str | None = None) -> bool:
    """Una entrega o un turno exitoso requiere devolución explícita del PM."""
    expected = entry.get("expected")
    if expected:
        report = os.path.join(os.path.dirname(os.path.abspath(root)), expected)
        since = datetime.datetime.fromisoformat(entry["ts"]).timestamp()
        if os.path.isfile(report) and os.path.getmtime(report) >= since:
            return True
    sid = entry.get("session")
    if sid and estado_puerto(root, sid) not in (None, "ocupada"):
        return turno_puerto(root, sid).get("outcome") == "succeeded"
    return False


def _rechazar_mecanico(root: str, ticket: str, previous: list, project: str) -> None:
    """PM-MECHANICAL-BY-CODE 2: el relanzamiento mecánico se rehúsa con el comando del PM (solo decide `request.check_mecanico`; aquí se juntan recibos, filas del gate y fases de `[retoque]`)."""
    if not previous:
        return
    intento, pid = previous[-1], (previous[-1].get("id") or "")
    cabeza = next((d.get("commit") or d.get("sha") for i, d, _ in leer_recibos(root) if i == pid), None)
    if not cabeza:
        try:
            from worktree import state as nucleo  # diferido: state importa el puerto
            cabeza = nucleo.git(project, "rev-parse", f"refs/heads/{intento.get('branch')}")
        except Exception:
            return
    if not cabeza:
        return
    from gate import runner as _gate, red as _rojo  # diferido: el gate cuelga del lanzador
    filas = [{"inicio": f.get("inicio"), "resultado": f.get("resultado"), "sha": f.get("sha"),
              "sin": f.get("sin") or [], "modo": f.get("modo"), "tiene_tests": "tests" in f,
              "tests_nulo": f.get("tests") is None, "cruza": _rojo._cruza_completa_pre_fix(f),
              "fallos_vacios": not f.get("fallos")} for f in _gate._filas_gate(project) if f.get("sha") == cabeza]
    try:
        mecanicas = ((gestion.leer(project).get("retoque") or {}).get("fases") or []) if gestion else []
    except ValueError:
        mecanicas = []  # config rota: sin fases no se rehúsa nada
    rechazo = rust_puente.llamar("motor", {"op": "request.check_mecanico", "root": root,
                                           "intento": pid, "cabeza": cabeza,
                                           "entregado": status_recibo(root, pid) == "delivered",
                                           "filas": filas, "mecanicas": mecanicas}).get("rechazo")
    if rechazo:
        raise ValueError(rechazo)


def read_dev_prompt(path: str, ticket: str) -> str:
    """El prompt del dev; si no abre con `TO:`, se lo pone el lanzador desde el ticket
    (`TO: dev-<ticket>`, la convención de los prompts reales) en vez de rechazarlo."""
    with open(path, encoding="utf-8-sig") as file:
        text = file.read()
    if re.fullmatch(r"TO:[ \t]+\S.*", text.partition("\n")[0]):
        return text
    return f"TO: dev-{ticket}\n\n{text}"


def _linea_limpia(root: str, linea: str) -> None:
    """LINEA-CIERRE-LIMPIO punto 4 (RUST-66 3e: relay-request::lineas_limpia): la línea
    declarada no arrastra commits de tickets dropped/closed fuera de main."""
    respuesta = rust_puente.llamar("request line", {"op": "line.exigir_limpia", "root": str(root), "nombre": linea})
    if "error" in respuesta:
        raise ValueError(respuesta["error"])


def lanzar(root: str, pm: str, ticket: str, prompt: str, sender: str | None = None, *, retry: bool = False, project: str | None = None, linea: str | None = None, harness: str | None = None, no_mecanico: str | None = None) -> str:
    """Encola un pedido en la cola de `inbox`. Vuelve al instante con el id del pedido."""
    sender = sender or pm
    if not NAME.match(pm):
        raise ValueError(f"bad pm {pm!r}")
    if not re.match(r"^[A-Za-z0-9._-]+$", ticket):
        raise ValueError(f"bad ticket {ticket!r}")
    prompt = os.path.abspath(os.path.expanduser(prompt))
    if not os.path.isfile(prompt): raise ValueError(f"prompt not found: {prompt}")
    if harness is not None:  # misma regla del despacho: ruta o nombre sin adapter se rechazan al encolar
        import harness as _puerto
        try: _puerto.cargar(_puerto._dir_adapters(), harness)
        except (ValueError, LookupError) as exc: raise ValueError(f"harness invalido {harness!r}: usa el nombre de un adapter registrado o nada para el del servicio ({exc})") from exc
    # Solo la cola del buzón se observa; la primitiva decide cuál es (2026-11-04).
    buzon = gestion.buzon(root) if gestion else os.path.realpath(root)
    if buzon != os.path.realpath(root): raise ValueError(f"{root} es el proyecto, no el buzón; ¿quisiste decir {buzon}?")
    if not os.path.isdir(root): raise ValueError(f"no existe el buzón {root}")
    origen = "resuelto desde --repo" if project is not None else "resuelto desde el cwd (sin --repo)"
    if project is None:
        result = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True); project = result.stdout.strip() if result.returncode == 0 else ""
    project = os.path.realpath(project) if project else ""
    if proyectos.es_copia_de_skill(project):
        raise ValueError(proyectos.texto_no_aplicacion(project, origen))
    if not project or not gestion or os.path.realpath(gestion.inbox_root(project)) != os.path.realpath(root):
        raise ValueError("indica --repo con el repositorio de aplicación cuyo .agent-relay/local.toml apunta a este buzón")
    linea = linea or _linea_ticket(gestion_de(root) or "", ticket)
    if not linea: exigir_sesion_pm(root, pm, project)  # también lo exige `relay dev_worktree linea abrir`
    if linea:
        ln = leer_linea(root, linea)
        if ln["pm"] != pm or os.path.realpath(ln["project"]) != project: raise ValueError(f"la línea {linea} es de {ln['pm']} en {ln['project']}")
        _linea_limpia(root, linea)
    qdir = queue_dir(root)
    crear_dir_estado(qdir)
    # Un ticket no se encola dos veces: un solo predicado decide el pedido abierto.
    with launch_lock(root):
        # RETRY-BLOQUEADO: los `.blocked` del ticket se identifican bajo el mismo
        # candado que encola; el relanzamiento los deja terminales al salir.
        bloqueados = _bloqueados_de(root, ticket) if retry else []
        registros = core_records.launch_records(root)
        abierto = pedido_abierto(root, ticket, retry=retry, registros=registros)
        # M-6778: the session of a superseded/discarded/closed request is not a
        # live dev of the ticket, even if its harness still reports it busy.
        from messaging import store as motor
        viva = next((e.get("session") for e in registros if e.get("ticket") == ticket
                     and e.get("session")
                     and motor.estado_recibo(root, e) not in motor.TERMINALES
                     and estado_puerto(root, e["session"]) == "ocupada"), None)
        if abierto or viva: raise ValueError(rust_puente.llamar("motor", {"op": "request.check_duplicado", "ticket": ticket, "pedido_abierto": abierto, "sesion_viva": viva})["error"])
        previous = [e for e in registros if e.get("ticket") == ticket and status_recibo(root, e.get("id") or "") not in FINAL]
        if previous and not retry and _review_pending(root, previous[-1]): raise ValueError(f"{ticket} tiene una entrega pendiente de revisión; solo una devolución explícita del PM permite --retry")
        if retry and not no_mecanico: _rechazar_mecanico(root, ticket, previous, project)
        exigir_descongelado(root, project, ticket, lanzables._archivos_ticket, gestion)
        stamp = datetime.datetime.now().astimezone().strftime("%Y%m%d%H%M%S")
        uniq = f"{ticket}--{pm}--{stamp}-{os.getpid()}"
        path = os.path.join(qdir, f"{uniq}.json")
        counter = 0
        known_ids = {e.get("id") for e in registros}
        while os.path.exists(path) or os.path.basename(path)[:-5] in known_ids:
            counter += 1; path = os.path.join(qdir, f"{uniq}-{counter}.json")
        uniq = os.path.basename(path)[:-5]
        expected = _infer_expected(ticket, prompt)
        data = {"id": uniq, "pm": pm, "ticket": ticket, "prompt": prompt, "from": sender, "created": now(), "status": "pending", "retry": retry, "project": project, "harness": harness}
        if expected: data["expected"] = expected
        if linea: data["linea"] = linea
        if no_mecanico: data["no_mecanico"] = no_mecanico
        escribir_estado(path, data)
    for pid in bloqueados:
        _superseder_bloqueado(root, pid, uniq)
    # SUPERSEDE-AL-ENTREGAR: el relanzamiento no toca la entrega anterior ni
    # le abre recibo propio; lo materializa entregar.
    if not retry:
        from messaging.store import proyectar_recibo
        proyectar_recibo(root, uniq, "encolado", **{k: v for k, v in data.items() if k not in ("id", "status")})
    return uniq
