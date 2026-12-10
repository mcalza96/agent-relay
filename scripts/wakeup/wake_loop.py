"""Wake loop bridge (RUST-54): decisions live in `relay motor`.

Same public surface as the retired nucleus. Wake, quota, blockage and
process-selection decisions run in the binary (`despertar.*` ops in
`crates/relay-engine/src/despertar*.rs`); record predicates still delegate
to `core.records` (their single home). Here only evidence is gathered
(cwd tables, launch records, thresholds) and effects run (locks, log and
mark files, signals, sends). No eligibility logic.
"""
from __future__ import annotations

import contextlib
import datetime
import fcntl
import glob
import importlib
import json
import os
import re
import signal
import subprocess
import sys
import threading
import time
import traceback
import uuid

import wakeup.wake_core as nucleo  # noqa: E402
import core.config as gestion  # noqa: E402
import harness as puerto  # noqa: E402
import core.pid as pid_vivo  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import procesos  # noqa: E402
from core import main as refmain  # noqa: E402
from core.lecturas import _tabla_cwd  # noqa: E402  CORTE-CAPAS-MAILBOX: capa 0
from core import bridge as _bridge  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from core.records import launch_records, LANZAR_DIR as _LANZAR_DIR  # noqa: E402  RUST-93B2-HUBS: lector único vivo
from core import rust_puente as _puente  # noqa: E402  RUST-54: las decisiones viven en el binario

# RUST-93B2-HUBS: reemplazos locales de lo que vivía en messaging/ (borrado).
# Solo stdlib + config viva + pares de puente ya
# existentes. Sin espejos de lógica nativa.
_FMT = "%Y-%m-%d %H:%M %z"  # mismo literal que el FMT retirado de store
_SUFIJOS_RECIBO = (".json.discarded", ".json.blocked", ".claim", ".json", ".delivery")


def _age_hours(sent: str, today: datetime.datetime) -> float | None:
    """Horas desde `sent` (FMT); None sin hora (copia de launch_queue.age_hours)."""
    try:
        return (today - datetime.datetime.strptime(sent, _FMT)).total_seconds() / 3600
    except ValueError:
        return None


def _asistente(root: str) -> str:
    """Buzón del asistente del dueño (traslado de to_owner.asistente: sin par
    de puente existente —verificado en notice.rs/config.rs—, es relectura de
    config viva, no espejo de lógica nativa)."""
    candidatos = []
    if gestion is not None:
        d = os.path.abspath(root)
        while True:
            candidatos.append(d)
            padre = os.path.dirname(d)
            if padre == d:
                break
            d = padre
        cwd = os.path.abspath(os.getcwd())
        if cwd not in candidatos:
            candidatos.append(cwd)
        for cand in candidatos:
            try:
                valor = gestion.asistente_dueno(cand)
            except Exception:
                continue
            if valor:
                return valor
        for cand in candidatos:
            try:
                v = _puente.llamar("config", {"op": "roles.valores",
                                              "proyecto": cand,
                                              "buzones": [], "roles": ["po"]})
                if v.get("error"):
                    continue
                buzon = (v.get("po") or "")
            except Exception:
                continue
            if buzon:
                return buzon
    try:
        v = _puente.llamar("config", {"op": "roles.valores", "proyecto": root,
                                      "buzones": [], "roles": ["po"]})
        historico = v.get("tecnica") or v.get("po") or ""
    except Exception:
        historico = ""
    if not historico:
        raise ValueError("sin buzón declarado para el rol po: el asistente del dueño no se inventa")
    return historico


def _plano(nombre: str) -> str:
    """Normalización del buzón (par existente: notice identidad.plain)."""
    return str(_puente.llamar("notice", {"op": "identidad.plain",
                                         "nombre": nombre or ""})["plano"])


def _enviar_buzon(root: str, buzon: str, remitente: str, texto: str,
                  clase: str | None = None) -> str | None:
    """Un aviso al buzón ya resuelto (par existente: inbox send).

    Replica store.send para este uso: normaliza, marca la clase, no duplica
    por nonce y despierta solo por modo (notice ruteo.despierta). Diferencias
    documentadas: sin copia al asistente por [decisión-dueño]/[al-dueño] (los
    llamadores ya multiparten a ambos) y sin validar_entrada de PM→PO (los
    remitentes aquí son de sistema).
    """
    import core.projects as _proyectos
    texto = " ".join((texto or "").split()).replace("|", "\\|")
    if not texto:
        raise ValueError("empty message")
    marcado = f"{texto} {{clase:{clase}}}" if clase else texto
    ahora = datetime.datetime.now().astimezone().strftime(_FMT)
    mid = _puente.llamar("inbox send", {
        "accion": "send", "root": root, "pm": buzon, "sender": remitente,
        "texto": marcado, "when": ahora, "pedido": "", "re": None,
        "evento": f"{marcado}#{uuid.uuid4().hex}",
    })["id"]
    if clase and _puente.llamar("notice", {"op": "ruteo.despierta",
                                          "clase": clase}).get("despierta"):
        with contextlib.suppress(Exception):
            _proyectos.suelto("despertar", root, buzon)
    return mid


def _aviso_estado(root: str, texto: str) -> None:
    """Clase consultable: solo constancia JSONL (copia de routing.enviar)."""
    base = os.path.abspath(root)
    destino = os.path.join(os.path.dirname(base), ".sesiones", "estado-avisos.jsonl")
    try:
        os.makedirs(os.path.dirname(destino), exist_ok=True)
        with open(destino, "a", encoding="utf-8") as f:
            f.write(json.dumps({"texto": texto, "ticket": None, "pr": None}) + "\n")
    except OSError:
        pass
    return None


@contextlib.contextmanager
def _bloqueo_lanzar(root: str):
    """Candado de la cola (copia de store.launch_lock_unico, vía core.paths)."""
    from core.paths import queue_dir, QUEUE_LOCK
    if getattr(_bloqueo_lanzar, "_activo", None) is None:
        _bloqueo_lanzar._activo = threading.local()
    if getattr(_bloqueo_lanzar._activo, "activo", False):
        raise ValueError("launch_lock already taken in this thread: it does not nest")
    os.makedirs(queue_dir(root), exist_ok=True)
    with open(os.path.join(queue_dir(root), QUEUE_LOCK), "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        _bloqueo_lanzar._activo.activo = True
        try:
            yield
        finally:
            _bloqueo_lanzar._activo.activo = False


def _escribir_estado(path, datos: dict) -> dict:
    """Escritura de la cola (copia de store.escribir_estado): recibos al
    puente (request transition), resto a JSON plano."""
    texto = str(path)
    if os.sep + _LANZAR_DIR + os.sep in texto:
        root = texto.split(os.sep + _LANZAR_DIR + os.sep, 1)[0]
        nombre = os.path.basename(texto)
        pid = nombre.split(".json")[0].split(".delivery")[0]
        carga = {k: v for k, v in datos.items() if not k.startswith("_")}
        carga["id"] = pid
        carga["_sufijo"] = next((s for s in _SUFIJOS_RECIBO if texto.endswith(s)), "")
        carga["_ruta"] = texto
        try:
            return _puente.llamar("request transition", {
                "id": pid, "datos": carga, "inbox": root,
                "actor": datos.get("por") or datos.get("actor") or "relay-py",
                "origen": "messaging.store"})
        except RuntimeError as exc:
            raise ValueError(f"projection of {pid} failed: {exc}") from exc
    tmp = texto + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump({k: v for k, v in datos.items() if not k.startswith("_")}, f,
                  ensure_ascii=False)
    os.replace(tmp, texto)
    return datos

BLOQUEO_LOG = ".wake-bloqueos.log"

VIGILANTE_LOG = ".vigilante-turnos.log"

REAP_LOCK_NAME = "reap.lock"


def log_path(root: str) -> str:
    return nucleo.ruta_log(root)


def log(root: str, pm: str, what: str) -> None:
    nucleo.registrar(root, pm, what)


def _notify_po_bloqueo(root: str, pm: str, msgs: list, reason: str) -> None:
    """One status notice per PM. The lock only covers the observation mark.

    The decision (which unread non-wake keys are new) comes from
    `despertar.bloqueo`; the file append and the send stay here.
    """
    if pm == nucleo.po(root) or not pm_sessions.managed(pm):
        return
    candidatos = [m for m in msgs if m.sender != "wake" and m.unread]
    if not candidatos:
        return
    with open(os.path.join(root, BLOQUEO_LOG), "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        enviados = {line.strip() for line in f}
        respuesta = _puente.llamar("motor", {
            "op": "despertar.bloqueo", "buzon": pm,
            "mensajes": [{"id": m.id, "sender": m.sender,
                          "unread": bool(m.unread), "sent": m.sent}
                         for m in candidatos],
            "enviados": sorted(enviados)})
        nuevos = respuesta.get("nuevos", [])
        for fila in nuevos:
            f.write(fila["clave"] + "\n")
            f.flush()
    if not nuevos:
        return
    ids = [m.id for m in candidatos]
    antiguo = min((m.sent for m in candidatos), default="(ninguno)")
    texto = (f"[bloqueo] {pm} {len(candidatos)} sin leer: {reason}; "
             f"ids {', '.join(ids[:5])}; más antiguo {antiguo}")
    try:
        _aviso_estado(root, texto)
    except Exception as e:
        log(root, pm, f"bloqueo PO failed {pm}: {e}\n{traceback.format_exc()}")


def _stale_bloqueos(root: str, pm: str, msgs: list) -> None:
    now = datetime.datetime.now().astimezone()
    limite = nucleo.topes(root)["bloqueo_stale_min"]
    visibles = [m for m in msgs if m.sender != "wake" and m.unread]
    stale = [m for m in visibles if (_age_hours(m.sent, now) or 0) * 60.0 > limite]
    if stale:
        _notify_po_bloqueo(root, pm, stale, f"sin leer >{limite}min")


def woken_ids(root: str, pm: str, sid: str) -> set[str]:
    """Ids a previous wake already announced to this session."""
    return nucleo.ids_anunciados(root, pm, sid)


def repo_arg(arg: str) -> str:
    """The app repo, never the mailbox: it may live in another repo."""
    repo = os.path.abspath(arg)
    if not os.path.exists(os.path.join(repo, ".git")):
        raise SystemExit(f"{arg}: no es un repo (sin .git); el barrido toma el repo de la app")
    return repo


def mailbox_root(arg: str) -> str:
    """The mailbox folder for a CLI argument that is the repo or the mailbox."""
    arg = os.path.abspath(arg)
    root = gestion.inbox_root(arg) if os.path.exists(os.path.join(arg, ".git")) else arg
    if not os.path.isdir(root):
        raise SystemExit(f"no existe el buzón {root}")
    return root


def _mtime(root: str, name: str) -> int:
    try:
        return int(os.path.getmtime(os.path.join(root, name)))
    except OSError:
        return 0


def _once(root: str, key: str) -> bool:
    """True the first time key is seen (inbox/.barrido-once)."""
    path = os.path.join(root, ".barrido-once")
    with open(path, "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        if key in {line.strip() for line in f}:
            return False
        f.write(key + "\n")
    return True


def prompt_text(row) -> str:
    """A stored user message as text, with its accents decoded."""
    try:
        return json.dumps(json.loads(row[0]), ensure_ascii=False) if row else ""
    except ValueError:
        return row[0]


def _ticket_from_title(title: str | None) -> str | None:
    if not title:
        return None
    m = re.search(r"dev\s+([\w-]+)", title, re.IGNORECASE)
    return m.group(1) if m else None


def _is_reported(ticket: str | None, repo: str) -> bool:
    """The ticket status cell reads `reported`, not a row substring."""
    # RUST-70-STATUS: the board is native.
    from core import rust_puente
    try:
        return bool(rust_puente.llamar(
            "status", {"op": "reportado", "gestion": gestion.raiz_gestion(repo),
                       "ticket": ticket or ""})["reportado"])
    except Exception:
        return False


def _expected_exists(expected: str | None, repo: str) -> bool:
    """Whether the expected artifact (report/file) exists."""
    if not expected:
        return False
    gr = gestion.raiz_gestion(repo)
    if "*" in expected:
        return bool(glob.glob(os.path.join(gr, expected)))
    abs_path = os.path.join(gr, expected) if not os.path.isabs(expected) else expected
    if os.path.exists(abs_path):
        return True
    return bool(glob.glob(os.path.join(gr, expected)))


def _registrar_vigilante(root: str, sid: str, sin_s: float, accion: str, detalle: str) -> None:
    """One line per cut: session, tokenless seconds and result."""
    with open(os.path.join(root, VIGILANTE_LOG), "a", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.write(json.dumps({"sid": sid, "sin_tokens_s": round(sin_s),
                            "accion": accion, "detalle": detalle},
                           ensure_ascii=False) + "\n")


def _git_common_dir(repo: str) -> str:
    """The git dir shared by the repo and all its worktrees."""
    try:
        d = dw_nucleo.git(repo, "rev-parse", "--git-common-dir")
        if not d:
            return os.path.join(repo, ".git")
        return d if os.path.isabs(d) else os.path.normpath(os.path.join(repo, d))
    except Exception:
        return os.path.join(repo, ".git")


def reap_lock_path(repo: str) -> str:
    """The anti-overlap lock: every worktree of a repo resolves to one file."""
    return os.path.join(os.path.realpath(_git_common_dir(repo)), REAP_LOCK_NAME)


def _reap_try_lock(repo: str):
    """Takes the anti-overlap lock without blocking; None when held."""
    path = reap_lock_path(repo)
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
    except OSError:
        pass
    try:
        fh = open(path, "w")
    except OSError:
        return open(os.devnull, "w")
    try:
        fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        fh.close()
        return None
    except OSError:
        pass
    return fh


def _inside(path: str, top: str) -> bool:
    path = os.path.realpath(path)
    return path == top or path.startswith(top + os.sep)


GRACIA_TERMINO_S = 2.0


def _propios_y_ancestros() -> set[int]:
    """This process and its ancestor chain: never touched."""
    yo = os.getpid()
    arbol: dict[int, int] = {}
    try:
        r = subprocess.run(["ps", "-A", "-o", "pid=,ppid="],
                           capture_output=True, text=True)
        for ln in (r.stdout or "").splitlines():
            partes = ln.split()
            if len(partes) != 2:
                continue
            try:
                arbol[int(partes[0])] = int(partes[1])
            except ValueError:
                continue
    except Exception:
        return {yo}
    cadena = {yo}
    p = yo
    while p in arbol and arbol[p] not in cadena and arbol[p] > 1:
        p = arbol[p]
        cadena.add(p)
    return cadena


def terminar_procesos_worktree(directorio: str, gracia_s: float = GRACIA_TERMINO_S,
                               tabla=None, matar=None, dormir=None,
                               excluir=(), tabla_argv=None, identidad=None) -> dict:
    """Ends processes with cwd or script in `directorio`; done/stuck/errors.

    Candidates come from `despertar.procesos` (cwd containment plus resolved
    script paths); signals, waits and identity checks stay here.
    """
    if not directorio or not os.path.isabs(directorio):
        return {"terminados": [], "siguen": [],
                "fallos": [f"directorio inválido: {directorio!r}"]}
    mata = matar or (lambda pid, sig: os.kill(pid, sig))
    duerme = dormir or time.sleep
    try:
        fuera = set(excluir) | _propios_y_ancestros()
    except Exception:
        fuera = set(excluir) | {os.getpid()}
    top = os.path.realpath(directorio)

    def _argv():
        if tabla_argv is not None:
            return dict(tabla_argv)
        if tabla is not None:
            return None
        try:
            return procesos._tabla_procesos()
        except Exception:
            return {}

    if identidad is not None:
        verificar = identidad
    elif tabla is None:
        verificar = procesos.identidad
    else:
        verificar = None

    def _resueltos() -> dict:
        """pid -> resolved script paths (first token, first non-option)."""
        resueltos: dict[int, list[str]] = {}
        for pid, entrada in (_argv() or {}).items():
            try:
                comando = entrada[1]
            except (TypeError, IndexError, KeyError):
                continue
            trozos = (comando or "").split()
            if not trozos:
                continue
            elegidos = [trozos[0]]
            for trozo in trozos[1:]:
                if not trozo.startswith("-"):
                    elegidos.append(trozo)
                    break
            try:
                reales = [os.path.realpath(t) for t in elegidos if os.path.isabs(t)]
            except Exception:
                continue
            if reales:
                try:
                    resueltos[int(pid)] = reales
                except (TypeError, ValueError):
                    pass
        return resueltos

    terminados: list[int] = []
    siguen: list[int] = []
    fallos: list[str] = []

    def _espera_muerte(pid: int, tope_s: float) -> bool:
        fin = time.monotonic() + tope_s
        while time.monotonic() < fin:
            if not pid_vivo.pid_vivo(pid):
                return True
            duerme(0.1)
        return not pid_vivo.pid_vivo(pid)

    def _candidatos():
        if tabla is None:
            try:
                vistos = _tabla_cwd()
            except Exception as e:
                fallos.append(f"no se pudo listar procesos: {e}")
                return []
        else:
            try:
                vistos = {int(p): os.path.realpath(c) for p, c in dict(tabla).items()}
            except Exception as e:
                fallos.append(f"tabla inválida: {e}")
                return []
        try:
            respuesta = _puente.llamar("motor", {
                "op": "despertar.procesos", "top": top,
                "vistos": {str(p): c for p, c in vistos.items()},
                "scripts": {str(p): r for p, r in _resueltos().items()}})
        except Exception as e:
            fallos.append(f"no se pudo seleccionar procesos: {e}")
            return []
        return sorted(respuesta.get("candidatos", []))

    def _id(pid):
        try:
            return verificar(pid)
        except Exception:
            return None

    def _cambio(pid, ahora):
        if ahora is None:
            terminados.append(pid)
        else:
            fallos.append(f"{pid}: identidad cambió")

    def _cambio_si(pid, inicial):
        if verificar is None:
            return False
        ahora = _id(pid)
        if ahora == inicial:
            return False
        _cambio(pid, ahora)
        return True

    vistos_ya = set()
    for _pasada in range(2):
        cands = [p for p in _candidatos() if p not in fuera and p not in vistos_ya]
        if not cands:
            break
        inicial = {p: _id(p) for p in cands}
        antes = len(terminados)
        for pid in cands:
            vistos_ya.add(pid)
            if verificar is not None and inicial[pid] is None:
                terminados.append(pid)
                continue
            if _cambio_si(pid, inicial[pid]):
                continue
            try:
                mata(pid, signal.SIGTERM)
            except ProcessLookupError:
                continue
            except Exception as e:
                fallos.append(f"{pid}: TERM falló: {e}")
                continue
            if _espera_muerte(pid, gracia_s):
                terminados.append(pid)
                continue
            if _cambio_si(pid, inicial[pid]):
                continue
            try:
                mata(pid, signal.SIGKILL)
            except ProcessLookupError:
                terminados.append(pid)
                continue
            except Exception as e:
                fallos.append(f"{pid}: KILL falló: {e}")
                siguen.append(pid)
                continue
            if _espera_muerte(pid, 2.0):
                terminados.append(pid)
            else:
                siguen.append(pid)
                fallos.append(f"{pid}: sigue vivo tras KILL")
        if len(terminados) == antes:
            break
    return {"terminados": terminados, "siguen": siguen, "fallos": fallos}


def worktrees(repo: str) -> list[str]:
    """The repo's other worktrees: a dev launched in one still works for this repo."""
    out = subprocess.run(["git", "-C", repo, "worktree", "list", "--porcelain"],
                         capture_output=True, text=True).stdout
    return [os.path.realpath(line[9:]) for line in out.splitlines()
            if line.startswith("worktree ")][1:]


CUOTA_PREFIJO = ".cuota-"
_CUOTA_ANOTADA: set[tuple] = set()


def ruta_cuota(root: str, harness: str) -> str:
    """The `<buzon>/.cuota-<harness>` mark (the name comes from the data)."""
    if not puerto.NOMBRE_RE.match(harness or ""):
        raise ValueError(f"harness invalido {harness!r}")
    return os.path.join(root, CUOTA_PREFIJO + harness)


def _comparables(hasta, ahora):
    """Same tz (or same naive) to compare safely with test doubles."""
    if hasta.tzinfo is None and ahora.tzinfo is not None:
        hasta = hasta.replace(tzinfo=ahora.tzinfo)
    elif hasta.tzinfo is not None and ahora.tzinfo is None:
        hasta = hasta.astimezone(datetime.timezone.utc).replace(tzinfo=None)
    return hasta, ahora


from core.records import (estado_pedido as _estado_pedido_base,  # CORTE-CAPAS-BOARD: capa 0
                          vivo_para as _vivo_para_base)


def estado_pedido(entry: dict, root: str, db_path=None, puerto=None, pedidos=None, lector=None) -> str:
    """Life of the order: delegates to the layer-0 primitive."""
    return _estado_pedido_base(entry, root, db_path=db_path, puerto=puerto, pedidos=pedidos, lector=lector)


def vivo_para(estado: str, cupo: bool) -> bool:
    """Fail-closed policy: delegates to the layer-0 primitive."""
    return _vivo_para_base(estado, cupo)


from core.records import vivos_en as _vivos_en_base


def vivos_en(root, *, estado_pedido=None, vivo_para=None,
             db_path=None, puerto=None, lector=None):
    """Quota count with the live predicates of the nucleus."""
    kw = {}
    if lector is not None:
        kw["lector"] = lector
    return _vivos_en_base(root,
                          estado_pedido=estado_pedido or globals()["estado_pedido"],
                          vivo_para=vivo_para or globals()["vivo_para"],
                          db_path=db_path, puerto=puerto, **kw)


def _tiene_demanda(gestion: str) -> bool:
    """Real demand: a launchable ticket short of quota, from the single list."""
    from board.launchable import _iter_sin_cupo
    return any(f["motivo"] is None for f in _iter_sin_cupo(gestion))


def puede_lanzar(gestion: str, *, tope=None, estado_pedido=None, vivo_para=None,
                 tiene_demanda=None, gestiones=None, vivos_local=None,
                 db_path=None, puerto=None, lector=None, recursos=None) -> tuple[bool, str | None]:
    """`(puede, motivo)`: delegates to the layer-0 primitive, injecting quota."""
    from core.records import puede_lanzar as _puede_lanzar
    extra = {}
    if lector is not None:
        extra["lector"] = lector
    return _puede_lanzar(
        gestion, tope=tope,
        vivos_en=lambda root, **kw: vivos_en(root, estado_pedido=estado_pedido,
                                             vivo_para=vivo_para, **kw),
        tiene_demanda=tiene_demanda if tiene_demanda is not None else _tiene_demanda,
        gestiones=gestiones, vivos_local=vivos_local, db_path=db_path, puerto=puerto,
        recursos=recursos, **extra)


def devs_sin_entregar(root: str, harness: str) -> list[dict]:
    """LIVE orders of this harness when the quota runs out (single criterion)."""
    out = []
    for entry in launch_records(root):
        if entry.get("harness") != harness or not entry.get("session"):
            continue
        if vivo_para(estado_pedido(entry, root), cupo=False):
            out.append(entry)
    return out


def atender_cuota(root: str, harness: str, reanudar, sesiones=None,
                  ahora=None, enviar=None) -> bool:
    """Writes the mark and warns once; True when it created the mark.

    The resume time and the text come from `despertar.cuota_atender`; the
    lock, the mark file and the sends stay here.
    """
    enviar = enviar or (lambda r, to, src, txt: _enviar_buzon(
        r, to, src, txt, "al-dueno" if to == _asistente(r) else "decision"))
    with _bloqueo_lanzar(root):
        ruta = ruta_cuota(root, harness)
        try:
            with open(ruta, encoding="utf-8") as f:
                previa = json.load(f)
        except (OSError, ValueError):
            previa = None
        ids = list(sesiones) if sesiones is not None else [
            e["session"] for e in devs_sin_entregar(root, harness)]
        if isinstance(reanudar, datetime.datetime):
            reanudar_iso = reanudar.isoformat()
        else:
            reanudar_iso = datetime.datetime.fromtimestamp(
                float(reanudar), tz=datetime.timezone.utc).isoformat()
        respuesta = _puente.llamar("motor", {"op": "despertar.cuota_atender",
                                             "harness": harness, "marca": previa,
                                             "reanudar": reanudar_iso, "sesiones": ids})
        if not respuesta.get("creada"):
            return False
        with open(ruta, "w", encoding="utf-8") as f:
            json.dump(respuesta["marca"], f, ensure_ascii=False)
        texto = respuesta["texto"]
        for dest in (_asistente(root), nucleo.po()):
            try:
                enviar(root, dest, "cuota", texto)
            except Exception:
                pass
        return True


def saltar_cuota(root: str, buzon: str, harness: str, ahora=None):
    """While the quota runs out, notes why in the log and returns the time."""
    ahora = ahora or datetime.datetime.now().astimezone()
    try:
        with open(ruta_cuota(root, harness), encoding="utf-8") as f:
            marca = json.load(f)
    except (OSError, ValueError, KeyError, TypeError):
        return None
    respuesta = _puente.llamar("motor", {"op": "despertar.cuota_hasta",
                                         "marca": marca,
                                         "ahora": ahora.timestamp()})
    ts = respuesta.get("hasta")
    if ts is None:
        return None
    hasta = datetime.datetime.fromtimestamp(ts, tz=datetime.timezone.utc).astimezone()
    clave = (os.path.abspath(root), harness, hasta.isoformat())
    if clave not in _CUOTA_ANOTADA:
        _CUOTA_ANOTADA.add(clave)
        log(root, buzon, f"cuota {harness} agotada hasta "
                         f"{hasta.isoformat(timespec='seconds')}: se omite el harness")
    return hasta


def enviar_con_cuota(root, buzon, harness, sid, texto, enviar, detectar):
    """The nucleus skips or pauses; the adapter only informs and delivers."""
    if saltar_cuota(root, buzon, harness) is not None:
        return False
    try:
        return enviar(sid, texto)
    except Exception as exc:
        reanudar = detectar(str(exc))
        if reanudar is not None:
            atender_cuota(root, harness, reanudar)
            return False
        raise


class _PrWatch:
    """The PR notice sweep is native: `relay pr_watch <repo>`, one notice per line."""

    @staticmethod
    def scan(repo: str) -> list[str]:
        binario = _puente._binario()
        if binario is None:
            return ["PRs: sin binario relay; se reintentará"]
        out = subprocess.run([str(binario), "pr_watch", repo], capture_output=True, text=True)
        return out.stdout.splitlines()


def contexto(root=None) -> dict:
    """Resolved data the port hands to the adapter in `crear(root)`."""
    from core import session_archive as archivo_sesiones
    u = nucleo.topes(root)
    extra = {"gestion": gestion, "inbox": _BuzonNativo(), "pm_sessions": pm_sessions,
             "roles": nucleo.RolesAdapters, "umbrales": nucleo.UmbralesAdapters,
             "nucleo": None,
             "dw_nucleo": dw_nucleo, "archivo": archivo_sesiones,
             "registrar": log, "enviar_con_cuota": enviar_con_cuota,
             "pid_vivo": pid_vivo.pid_vivo}
    for nombre in ("proyectos", "focus", "stale_worktrees", "vigilar",
                   "despertar_nucleo", "lanzar", "tick_plazo"):
        try:
            destino = _bridge.destino_de(nombre) if nombre in _bridge.MODULES else nombre
            extra[nombre] = importlib.import_module(destino)
        except (ImportError, ValueError):
            extra[nombre] = None
    extra["pr_watch"] = _PrWatch
    extra["nucleo"] = sys.modules[__name__]
    return {"registro": pm_sessions, "plano": _plano,
            "archivo": archivo_sesiones,
            "numeros": {"ocupada_frescura_s": u["ocupada_frescura_s"],
                        "cuota_reanudar_min": 60.0,  # wakeup_config::CUOTA_REANUDAR_MIN
                        "ms_por_seg": 1000.0,  # wakeup_config::MS_POR_SEG
                        "seg_por_min": 60.0,  # wakeup_config::SEG_POR_MIN
                        "_extra": extra},
            "registrar": log, "enviar_con_cuota": enviar_con_cuota}


REAP_DIR = ".sesiones"
REAP_JSONL = "reap.jsonl"
REAP_CURSOR = "reap-cursor.json"


class _BuzonNativo:
    """Fachada mínima del buzón para `contexto()["..."]["_extra"]["inbox"]`.

    BLOQUEADOR parcial: los adapters (fuera de scope) leían mensajes
    estructurados (`messages`, `texto_usuario`, `commands`, `pause`, ...)
    y no existe par de puente que los devuelva (solo `leer` en texto).
    Lo que sí tiene par existente funciona; el resto falla explícito para
    que el ticket de adapters lo migre sin adivinar.
    """

    plain = staticmethod(_plano)
    launch_records = staticmethod(launch_records)

    @staticmethod
    def mailboxes(root: str) -> list[str]:
        return list(_puente.llamar("inbox", {"accion": "buzones",
                                            "root": root})["buzones"])

    @staticmethod
    def send(root: str, to: str, sender: str, text: str, **kw) -> str | None:
        return _enviar_buzon(root, to, sender, text, kw.get("clase"))

    @staticmethod
    def _retirado(nombre: str):
        raise RuntimeError(f"inbox.{nombre}: retirado con el módulo mailbox; "
                           f"sin par de puente estructurado (ver RUST-93B2-HUBS)")

    def messages(self, *a, **k):
        self._retirado("messages")

    def texto_usuario(self, *a, **k):
        self._retirado("texto_usuario")

    def commands(self, *a, **k):
        self._retirado("commands")

    def path_of(self, *a, **k):
        self._retirado("path_of")

    def named_mailbox(self, *a, **k):
        self._retirado("named_mailbox")

    def pause(self, *a, **k):
        self._retirado("pause")


def _ruta_reap(root: str, nombre: str) -> str:
    """`<gestion>/.sesiones/<nombre>`; root is always `<gestion>/inbox`."""
    return os.path.join(os.path.dirname(os.path.abspath(root)), REAP_DIR, nombre)


def _cursor_leer(root: str) -> dict:
    try:
        with open(_ruta_reap(root, REAP_CURSOR), encoding="utf-8") as f:
            datos = json.load(f)
        if isinstance(datos, dict):
            return {str(k): float(v) for k, v in datos.items()}
    except (OSError, ValueError, TypeError):
        pass
    return {}


def _cursor_guardar(root: str, cursor: dict) -> None:
    destino = _ruta_reap(root, REAP_CURSOR)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    tmp = destino + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(cursor, f, ensure_ascii=False, sort_keys=True)
    os.replace(tmp, destino)


def _reap_ultima(root: str, buzon: str) -> dict | None:
    """Last real reap.jsonl row of this mailbox."""
    try:
        with open(_ruta_reap(root, REAP_JSONL), encoding="utf-8") as f:
            filas = [json.loads(linea) for linea in f if linea.strip()]
    except (OSError, ValueError):
        return None
    for fila in reversed(filas):
        if isinstance(fila, dict) and fila.get("buzon") == buzon:
            return fila
    return None


def _reap_registrar(root: str, repo: str, duracion_s: float, sesiones: int,
                    ahora: float | None = None, ruta: str | None = None) -> dict:
    ahora = time.time() if ahora is None else ahora
    fila = {"ts": ahora, "buzon": os.path.abspath(root), "repo": os.path.abspath(repo),
            "duracion_s": round(duracion_s, 3), "sesiones": sesiones}
    destino = ruta or _ruta_reap(root, REAP_JSONL)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    with open(destino, "a", encoding="utf-8") as f:
        f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")
    return fila


def _ex_pms_pendientes(root: str | None) -> set:
    """Ex-PMs the reap may still delete (handoff in registry or log)."""
    if not root:
        return set()
    ids: set = set()
    for entry in pm_sessions.registry(root).values():
        if isinstance(entry, dict) and entry.get("replaces"):
            ids.add(entry["replaces"])
    try:
        with open(nucleo.ruta_log(root), encoding="utf-8") as f:
            for line in f:
                match = re.search(r"\brelevo\s+(\S+)\s*->\s*(\S+)", line)
                if match:
                    ids.add(match.group(1))
    except OSError:
        pass
    return ids


def avisar_reap_lento(root, duracion_s, umbral_s, buzon=None, send=None):
    """Warns the PO when the pass took longer than the threshold, else writes nothing.

    `send(root, nucleo.po(root), "barrido", texto)` is the only effect. Returns the
    notice text, or None when the pass stayed within the threshold.
    """
    if duracion_s <= umbral_s:
        return None
    destino = buzon or root
    texto = (f"[bloqueo] reap de {destino} tardo {duracion_s:.0f} s "
             f"(umbral {umbral_s:g} s): la maquina quedo al 100% de CPU. "
             f"Revisa <gestion>/.sesiones/reap.jsonl antes de bajar el intervalo a 60 s.")
    if send is not None:
        send(root, nucleo.po(root), "barrido", texto)
    else:
        _enviar_buzon(root, nucleo.po(), "barrido", texto, "decision")
    return texto


def ciclo_incremental(repo: str, root: str, correr, candidatas_fn,
                      en_seco: bool = False, ahora: float | None = None,
                      registrar=None, avisar=None) -> dict:
    """One pass: cursor, adapter-chosen selection, run and notice."""
    t0 = time.monotonic()
    ahora_s = time.time() if ahora is None else ahora
    u = nucleo.topes(root)
    buzon = os.path.abspath(root)
    cursor = _cursor_leer(root).get(buzon, 0)
    candidatas, max_upd = candidatas_fn(
        cursor, ahora_s * 1000.0,  # wakeup_config::MS_POR_SEG
        u["inactividad_min"] * 60.0 * 1000.0)  # SEG_POR_MIN
    aviso = None
    correr()
    try:
        from sweep import stale_worktrees
        for linea in stale_worktrees.reap(repo, refmain.NOMBRE, stale_worktrees.in_use(),
                                          stale_worktrees.OLDER_POR_DEFECTO,
                                          now=ahora_s, dry=en_seco):
            log(root, "worktrees", linea)
    except Exception as exc:
        log(root, "worktrees", f"reap falló: {exc}")
    duracion = time.monotonic() - t0
    if not en_seco:
        todos = _cursor_leer(root)
        todos[buzon] = max_upd
        _cursor_guardar(root, todos)
        (registrar or _reap_registrar)(root, repo, duracion, len(candidatas), ahora_s)
        aviso = (avisar or avisar_reap_lento)(
            root, duracion, 30.0, buzon=os.path.basename(root))  # wakeup_config::REAP_ALARMA_S
        if aviso:
            log(root, "reap", aviso)
    return {"duracion_s": duracion, "sesiones": len(candidatas), "aviso": aviso}


def evidencia_entrega(sid: str, ticket: str | None, repo: str, root: str,
                      tiene_inbox_send) -> bool:
    """Deliverable evidence: PM message, reported row or expected artifact."""
    if not ticket or ticket == "?":
        return bool(tiene_inbox_send())
    if tiene_inbox_send() or _is_reported(ticket, repo):
        return True
    exp = next((e.get("expected") for e in launch_records(root)
                if e.get("session") == sid and e.get("expected")), None)
    if exp and _expected_exists(exp, repo):
        return True
    gr = gestion.raiz_gestion(repo)
    return any(glob.glob(os.path.join(gr, "epic-*", "reports", f"{ticket}.{ext}"))
               for ext in ("md", "*"))


def dispatch(root: str, pm: str, sid: str, text: str, *, encontrar, ocupada,
             enviar, preparar=None, registrar=None) -> bool:
    """One turn per recipient; the adapter provides find/busy/send."""
    try:
        with pm_sessions.locked(root):
            if encontrar(pm) != sid or ocupada(sid):
                return False
            enviar(sid, preparar(text) if preparar else text)
            return True
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        (registrar or log)(root, pm, f"wake failed for {sid}: {exc}")
        return False


def reanudar_cuota(root: str, harness: str, ahora=None) -> list[str]:
    """Past the hour: clears the mark and requeues ONLY `marca["sesiones"]`."""
    ahora = ahora or datetime.datetime.now().astimezone()
    with _bloqueo_lanzar(root):
        ruta = ruta_cuota(root, harness)
        try:
            with open(ruta, encoding="utf-8") as f:
                marca = json.load(f)
            hasta = datetime.datetime.fromisoformat(marca["hasta"])
            sesiones = list(marca.get("sesiones") or [])
            hasta, ahora = _comparables(hasta, ahora)
        except (OSError, ValueError, KeyError, TypeError):
            return []
        if hasta > ahora:
            return []
        respuesta = _puente.llamar("motor", {"op": "despertar.cuota_reanudar",
                                             "marca": marca,
                                             "registros": [
                                                 {"session": e.get("session"), "id": e.get("id")}
                                                 for e in launch_records(root)]})
        reencolados = respuesta.get("reencolados", [])
        os.remove(ruta)
        qdir = os.path.join(root, dw_nucleo.LANZAR_DIR)
        stamp = ahora.strftime("%Y%m%d%H%M%S")
        salidos: list[str] = []
        vistos: set[str] = set()
        for rid in reencolados:
            if rid in vistos:
                continue
            vistos.add(rid)
            entry = next((e for e in launch_records(root) if e.get("id") == rid), None)
            if entry is None:
                continue
            pid = f"{entry['ticket']}--{entry.get('pm') or 'PO'}--{stamp}-cuota-{entry['id']}"
            datos = {k: v for k, v in entry.items() if not k.startswith("_")}
            datos.update(id=pid, status="pending", retry=True,
                         cuota_reencolado=entry["id"])
            datos.pop("session", None)
            _escribir_estado(os.path.join(qdir, pid + ".json"), datos)
            salidos.append(entry["id"])
        log(root, "cuota", f"reanudado {harness}; reencolados {len(salidos)}")
        return salidos
