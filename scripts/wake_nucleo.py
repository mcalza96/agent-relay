"""Nucleo agnostico del wake: lo que no toca el harness (WAKE-NUCLEO, WAKE-ADAPTER-FINO).

Log, identidad, cursor/reap, evidencia, dispatch, vigilancia y cupo viven aqui;
el adapter entrega la base y ejecuta. No nombra ningun harness.
"""
from __future__ import annotations

import datetime
import fcntl
import glob
import json
import os
import re
import signal
import subprocess
import time

import despertar_nucleo as nucleo  # noqa: E402
import gestion  # noqa: E402
import al_dueno  # noqa: E402
import harness as puerto  # noqa: E402
import inbox  # noqa: E402
import pid_vivo  # noqa: E402
import pm_sessions  # noqa: E402
import roles  # noqa: E402
import umbrales  # noqa: E402
from dw import nucleo as dw_nucleo  # noqa: E402

BLOQUEO_LOG = ".wake-bloqueos.log"

VIGILANTE_LOG = ".vigilante-turnos.log"

REAP_LOCK_NAME = "reap.lock"

def log_path(root: str) -> str:
    return nucleo.ruta_log(root)

def log(root: str, pm: str, what: str) -> None:
    nucleo.registrar(root, pm, what)

def _notify_po_bloqueo(root: str, pm: str, msgs: list, reason: str) -> None:
    """Una alerta por PM/mensaje. El lock cubre comprobar, entregar y marcar."""
    # Solo se escala lo que el PO puede resolver: el buzón de un PM sin sesión o atrasado. Ni el PO
    # (una alerta no genera otra sobre sí misma) ni buzones sin sesión opencode por diseño
    # (claude-code, pr-watch, devs ya cerrados): 2026-11-09..13 fueron 56 alertas de ruido.
    if pm == roles.po(root) or not pm_sessions.managed(pm):
        return
    with open(os.path.join(root, BLOQUEO_LOG), "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        sent = {line.strip() for line in f}
        for m in msgs:
            key = f"{pm} {m.id}"
            if key in sent:
                continue
            try:
                inbox.send(root, roles.po(root), "wake", f"[bloqueo] {pm} {m.id} {reason} ({m.sent}). "
                           "Revisa su sesión o reasigna el mensaje.")
            except Exception as e:
                log(root, pm, f"bloqueo PO failed {m.id}: {e}")
                continue  # un envío fallido sigue pendiente
            f.write(key + "\n")
            f.flush()
            sent.add(key)

def _stale_bloqueos(root: str, pm: str, msgs: list) -> None:
    now = datetime.datetime.now().astimezone()
    limite = umbrales.leer(root)["bloqueo_stale_min"]
    stale = [m for m in msgs if (inbox.age_hours(m.sent, now) or 0) * umbrales.MIN_POR_HORA > limite]
    if stale:
        _notify_po_bloqueo(root, pm, stale, f"sin leer >{limite}min")

def woken_ids(root: str, pm: str, sid: str) -> set[str]:
    """Ids que un despertar anterior ya anuncio a esta sesion. Delega en el nucleo."""
    return nucleo.ids_anunciados(root, pm, sid)

def repo_arg(arg: str) -> str:
    """El repo de la app, nunca el buzón: puede vivir en otro repo (.scrum.toml)."""
    repo = os.path.abspath(arg)
    if not os.path.exists(os.path.join(repo, ".git")):
        raise SystemExit(f"{arg}: no es un repo (sin .git); el barrido toma el repo de la app")
    return repo

def mailbox_root(arg: str) -> str:
    """The mailbox folder for a CLI argument that is either the repo or the mailbox itself."""
    arg = os.path.abspath(arg)
    root = gestion.inbox_root(arg) if os.path.exists(os.path.join(arg, ".git")) else arg
    if not os.path.isdir(root):  # a stale path (an old plugin, a moved mailbox): stop, create nothing
        raise SystemExit(f"no existe el buzón {root}")
    return root

def _mtime(root: str, name: str) -> int:
    try:
        return int(os.path.getmtime(os.path.join(root, name)))
    except OSError:
        return 0

def _once(root: str, key: str) -> bool:
    """True the first time key is seen (inbox/.barrido-once): one alert per idle stretch or pause."""
    path = os.path.join(root, ".barrido-once")
    with open(path, "a+", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        if key in {line.strip() for line in f}:
            return False
        f.write(key + "\n")
    return True

def prompt_text(row) -> str:
    """A stored user message as text, with its accents decoded: JSON escapes them."""
    try:
        return json.dumps(json.loads(row[0]), ensure_ascii=False) if row else ""
    except ValueError:
        return row[0]

def _ticket_from_title(title: str | None) -> str | None:
    if not title:
        return None
    m = re.search(r"dev\s+([\w-]+)", title, re.IGNORECASE)
    return m.group(1) if m else None

def _is_dev(parent_id, title) -> bool:
    if parent_id is not None:
        return True
    if title and isinstance(title, str) and title.lower().lstrip().startswith("dev"):
        return True
    # también title LIKE 'dev %' (con espacio) ya cubierto
    return False

def _is_reported(ticket: str | None, repo: str) -> bool:
    if not ticket:
        return False
    # solo lectura, busca en epic-*/STATUS.md y STATUS*.md (gestion-aware)
    gr = gestion.raiz_gestion(repo)
    patterns = [os.path.join(gr, "epic-*", "STATUS.md"),
                os.path.join(gr, "epic-*", "STATUS-*.md")]
    for pat in patterns:
        for path in glob.glob(pat):
            try:
                with open(path, encoding="utf-8") as f:
                    for line in f:
                        if ticket in line and "reported" in line.lower():
                            return True
            except Exception:
                continue
    return False

def _load_log_sids(root: str) -> set[str]:
    """sids que pasaron por lanzar/log de este buzón. Sin log, ninguno: el reap de un proyecto
    nunca reclama devs de otro (2026-11-18: agent-relay, recién creado y sin log, avisó por dos
    devs de costos en su propio buzón)."""
    lp = os.path.join(root, ".lanzar", "log")
    try:
        with open(lp, encoding="utf-8") as f:
            sids = set()
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    e = json.loads(line)
                    sid = e.get("session")
                    if sid:
                        sids.add(sid)
                except Exception:
                    continue
            return sids
    except FileNotFoundError:
        return set()

def _load_log_expected(root: str) -> dict[str, str]:
    """expected por sid desde log (si lanzador lo anotó)."""
    lp = os.path.join(root, ".lanzar", "log")
    out: dict[str, str] = {}
    try:
        with open(lp, encoding="utf-8") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    e = json.loads(line)
                    sid = e.get("session")
                    exp = e.get("expected")
                    if sid and exp:
                        out[sid] = exp
                except Exception:
                    continue
    except FileNotFoundError:
        pass
    return out

def _expected_exists(expected: str | None, repo: str) -> bool:
    """verifica si el artefacto esperado existe (reporte/archivo)."""
    if not expected:
        return False
    gr = gestion.raiz_gestion(repo)
    # expected es relativo al repo (ej epic-x/reports/T-1.md)
    # permite patrón con * si viene de heurística
    if "*" in expected:
        return bool(glob.glob(os.path.join(gr, expected)))
    abs_path = os.path.join(gr, expected) if not os.path.isabs(expected) else expected
    if os.path.exists(abs_path):
        return True
    # fallback: glob por si es relativo sin epic específico
    return bool(glob.glob(os.path.join(gr, expected)))

def _managed_commits(root: str, entry: dict) -> list[str]:
    try:
        with open(os.path.join(root, ".lanzar", entry["id"] + ".delivery"), encoding="utf-8") as f:
            delivery = json.load(f)
        if any(delivery.get(key) != entry.get(key) for key in
               ("id", "project", "branch", "base", "gestion", "directory", "session")):
            return []
        sha = delivery["commit"]
        if not re.fullmatch(r"[0-9a-f]{40}", sha) or sha == entry["base"]:
            return []
        if subprocess.run(["git", "-C", entry["project"], "merge-base", "--is-ancestor", entry["base"], sha],
                          capture_output=True).returncode:
            return []
        result = subprocess.run(["git", "-C", entry["project"], "rev-list", f"{entry['base']}..{sha}"],
                                capture_output=True, text=True, check=True)
        return result.stdout.split()
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        return []

def _accion_previa(root: str, sid: str) -> str | None:
    """Última acción del vigilante sobre la sesión según el log (de aquí se
    deriva el conteo de cortes, sin archivo de estado aparte)."""
    try:
        with open(os.path.join(root, VIGILANTE_LOG), encoding="utf-8") as f:
            ultima = None
            for line in f:
                try:
                    e = json.loads(line)
                except ValueError:
                    continue
                if isinstance(e, dict) and e.get("sid") == sid and e.get("accion") in ("corte", "bloqueo"):
                    ultima = e["accion"]
            return ultima
    except FileNotFoundError:
        return None

def _registrar_vigilante(root: str, sid: str, sin_s: float, accion: str, detalle: str) -> None:
    """Una línea por corte: sesión, segundos sin tokens y resultado."""
    with open(os.path.join(root, VIGILANTE_LOG), "a", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.write(json.dumps({"sid": sid, "sin_tokens_s": round(sin_s),
                            "accion": accion, "detalle": detalle},
                           ensure_ascii=False) + "\n")

def _form_kind(form) -> str | None:
    if not isinstance(form, dict):
        return None
    meta = form.get("metadata")
    if isinstance(meta, dict) and isinstance(meta.get("kind"), str):
        return meta["kind"]
    return None

def _lanzar_sids(root: str) -> set[str]:
    """Sesiones que lanzar.py registró en inbox/.lanzar/log."""
    try:
        return _load_log_sids(root) | {e.get("session") for e in inbox.launch_records(root)
                                                     if e.get("session")}
    except Exception:
        return set()

def _git_common_dir(repo: str) -> str:
    """El dir git compartido por el repo y todos sus worktrees.

    Si git no lo resuelve, cae a repo/.git: el reap sigue igual.
    """
    # Una sola lectura por repo: `dw.nucleo.git` recuerda `--git-common-dir`.
    try:
        d = dw_nucleo.git(repo, "rev-parse", "--git-common-dir")
        if not d:
            return os.path.join(repo, ".git")
        return d if os.path.isabs(d) else os.path.normpath(os.path.join(repo, d))
    except Exception:
        return os.path.join(repo, ".git")

def reap_lock_path(repo: str) -> str:
    """El candado anti-solape del repo: vive en git-common-dir, así dos worktrees
    del mismo repo resuelven al mismo archivo (realpath: /var es /private/var)."""
    return os.path.join(os.path.realpath(_git_common_dir(repo)), REAP_LOCK_NAME)

def _reap_try_lock(repo: str):
    """Toma el candado anti-solape sin bloquear. Retorna el archivo con el
    candado tomado, o None si otro --reap lo tiene (el que llega sale con 0).

    Si el archivo no se abre o el flock falla por otra causa, retorna un archivo
    sin candado real: el reap sigue (la disponibilidad manda sobre la exclusión).
    """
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
        pass  # flock no disponible: sigue sin exclusión antes que romper el reap
    return fh

def _inside(path: str, top: str) -> bool:
    path = os.path.realpath(path)
    return path == top or path.startswith(top + os.sep)


# -- PROCESOS-HUERFANOS: una sola regla por cwd, sin nombrar harnesses --------
# Cuando el núcleo da a un dev por terminado, todo proceso con cwd dentro de
# su worktree muere con él (sea quien sea su padre): así ningún complemento
# por directorio se acumula. La usan la detección (`vigilar.avisar_terminados`)
# y el retiro (`dw/nucleo._retirar_worktree`): un punto cubre ambas.

GRACIA_TERMINO_S = 2.0  # entre SIGTERM y SIGKILL; se anota en el reporte, no es tope de umbrales


def _propios_y_ancestros() -> set[int]:
    """Este proceso y su cadena de ancestros: nunca se tocan."""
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


def terminar_procesos_worktree(directorio: str, gracia_s: float = GRACIA_TERMINO_S,
                               tabla=None, matar=None, dormir=None,
                               excluir=()) -> dict:
    """Termina procesos con cwd en `directorio`; devuelve terminados/siguen/fallos.

    Excluye este proceso y sus ancestros; SIGTERM y luego SIGKILL. Nada fuera
    del directorio; una ruta no absoluta se rechaza sin tocar nada.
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
    if tabla is None:
        try:
            vistos = _tabla_cwd()
        except Exception as e:
            return {"terminados": [], "siguen": [],
                    "fallos": [f"no se pudo listar procesos: {e}"]}
    else:
        try:
            vistos = {int(p): os.path.realpath(c) for p, c in dict(tabla).items()}
        except Exception as e:
            return {"terminados": [], "siguen": [],
                    "fallos": [f"tabla inválida: {e}"]}
    cands = [p for p in _en_worktree(vistos, top) if p not in fuera]
    terminados: list[int] = []
    siguen: list[int] = []
    fallos: list[str] = []

    def _espera_muerte(pid: int, tope_s: float) -> bool:
        # La prueba de vida vive en un solo punto (`pid_vivo.pid_vivo`): un
        # zombi cuenta como muerto, sin `kill(pid, 0)` en este módulo.
        fin = time.monotonic() + tope_s
        while time.monotonic() < fin:
            if not pid_vivo.pid_vivo(pid):
                return True
            duerme(0.1)
        return not pid_vivo.pid_vivo(pid)

    for pid in cands:
        try:
            mata(pid, signal.SIGTERM)
        except ProcessLookupError:
            continue  # murió solo entre el listado y el TERM
        except Exception as e:
            fallos.append(f"{pid}: TERM falló: {e}")
            continue
        if _espera_muerte(pid, gracia_s):
            terminados.append(pid)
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
    return {"terminados": terminados, "siguen": siguen, "fallos": fallos}


def detectar_terminados(h, root: str, candidatas=(), sesiones=None,
                        en_seco: bool = False) -> list[str]:
    """Paso común de detección para el barrido: comparte cursor y dedup con el reap.

    El llamador tomó el candado y calculó `candidatas`; aquí solo corre el paso
    del núcleo contra el puerto. Sin telemetría del reap.
    """
    import barrido  # perezoso: barrido importa wake_nucleo
    import vigilar  # perezoso: vigilar importa wake_nucleo
    barrido.CANDIDATAS_REAP[root] = set(candidatas)
    try:
        return vigilar.avisar_terminados(h, root, en_seco=en_seco, sesiones=sesiones)
    finally:
        barrido.CANDIDATAS_REAP.pop(root, None)

def worktrees(repo: str) -> list[str]:
    """The repo's other worktrees: a dev launched in one still works for this repo."""
    out = subprocess.run(["git", "-C", repo, "worktree", "list", "--porcelain"],
                         capture_output=True, text=True).stdout
    return [os.path.realpath(line[9:]) for line in out.splitlines()
            if line.startswith("worktree ")][1:]


# -- CUOTA-AGOTADA: pausa por harness, aviso unico y reanudacion ---------------
# El nucleo no nombra ningun proveedor: cada adapter le entrega ya parseada la
# hora de reanudacion y la lista de devs sin entrega. Todo lo que sigue es
# politica comun (marca, aviso, salto, reencolado), sin texto de proveedor.

CUOTA_PREFIJO = ".cuota-"
# ASISTENTE-DUENO: el asistente se antepone en `atender_cuota` desde la
# configuración (`al_dueno.asistente`, default `claude`); el PO se resuelve
# al avisar (`roles.po()`), nunca al importar: un cambio de config rige ya.
_CUOTA_ANOTADA: set[tuple] = set()  # una linea por episodio, no por buzón


def ruta_cuota(root: str, harness: str) -> str:
    """La marca `<buzon>/.cuota-<harness>` (el nombre viene de los datos)."""
    if not puerto.NOMBRE_RE.match(harness or ""):
        raise ValueError(f"harness invalido {harness!r}")
    return os.path.join(root, CUOTA_PREFIJO + harness)


def _comparables(hasta, ahora):
    """Mismo tz (o mismo naive) para comparar sin sorpresas con dobles de test."""
    if hasta.tzinfo is None and ahora.tzinfo is not None:
        hasta = hasta.replace(tzinfo=ahora.tzinfo)
    elif hasta.tzinfo is not None and ahora.tzinfo is None:
        hasta = hasta.astimezone(datetime.timezone.utc).replace(tzinfo=None)
    return hasta, ahora


def cuota_hasta(root: str, harness: str, ahora=None):
    """Hora vigente de la marca, o None si no hay marca o ya paso."""
    ahora = ahora or datetime.datetime.now().astimezone()
    try:
        with open(ruta_cuota(root, harness), encoding="utf-8") as f:
            hasta = datetime.datetime.fromisoformat(json.load(f)["hasta"])
        hasta, ahora = _comparables(hasta, ahora)
    except (OSError, ValueError, KeyError, TypeError):
        return None
    return hasta if hasta > ahora else None


# -- ESTADO-PEDIDO: un solo predicado de vida, una sola politica ---------------
# CUPO-MAQUINA: el tope dejó de ser un literal del núcleo; vive en umbrales.
# MAX_GLOBAL queda como alias de compatibilidad para los consumidores y tests
# que aún lo leen: la decisión la toma `puede_lanzar`, no esta constante.
MAX_GLOBAL = umbrales.cupo_maquina


def _rechazo_entrega_en_cola(root: str, candidate: dict, gestion: str | None = None) -> str | None:
    """ENTREGA-EN-COLA-VIVA: no relanzar un ticket con entrega en la cola del gate.

    El recibo lo escribe el gate al terminar; mientras la fila siga
    `encolado`/`corriendo` el pedido esta vivo para el cupo. Nombrar el `G-…`
    evita que el PM relance a ciegas mientras el gate espera su turno.
    """
    ticket = candidate.get("ticket")
    if not ticket:
        return None
    import gate_cola  # perezoso: la cola no se abre fuera del tick
    gestion = gestion or inbox._gestion_de(root) or os.path.dirname(os.path.abspath(root))
    viva = next((p for p in gate_cola._leer(gestion)
                 if p.get("tipo") == "entrega" and p.get("ticket") == ticket
                 and p.get("estado") in gate_cola.VIVOS), None)
    if viva is None:
        return None
    return (f"en cola, no reintentes: {ticket} tiene la entrega {viva['id']} "
            f"esperando en la cola del gate ({viva.get('estado')}); "
            "espera a que termine antes de relanzar")


def estado_pedido(entry: dict, root: str, db_path: str | None = None, puerto=None,
                  pedidos=None) -> str:
    """Vida del pedido: `vivo`, `terminal` o `desconocido`. Unico filtro del nucleo.

    ENTREGA-EN-COLA-VIVA: una entrega `encolado`/`corriendo` en la cola del gate
    mantiene vivo al pedido aunque el dev ya este idle y sin recibo (el recibo
    lo escribe el gate al terminar, como siempre). Un solo punto: lo ven el
    cupo, `lanzables` y el PM. `pedidos` es la cola ya leida por `vivos_en`:
    una sola apertura para toda la pasada, no una por lanzamiento.
    """
    pid, sid = entry.get("id"), entry.get("session")
    recibo = os.path.join(root, ".lanzar", pid + ".delivery") if pid else ""
    # Antes del atajo terminal: el dev ya termino, pero su gate sigue esperando.
    if (pid and not os.path.exists(recibo)
            and entry.get("status") not in dw_nucleo.FINAL):
        try:
            import gate_cola  # perezoso: la cola no se abre en el camino terminal
            if pedidos is None:  # llamada suelta: el solicitante abre la cola
                gestion = os.path.dirname(os.path.abspath(root))
                pedidos = gate_cola._leer(gestion)
            viva = any(
                p.get("tipo") == "entrega" and p.get("request_id") == pid
                and p.get("estado") in gate_cola.VIVOS
                for p in pedidos)
        except Exception:
            viva = False  # sin cola legible, no se inventa vida
        if viva:
            return "vivo"
    if (entry.get("status") in dw_nucleo.FINAL
            or (pid and os.path.exists(recibo))
            or (sid and sid in inbox.devs_procesados(root))):
        estado = "terminal"
    else:
        if not pid:
            return "desconocido"  # sin id no hay observacion ni archivo fiables
        try:
            if puerto is None:
                from lanzar import _puerto  # perezoso: lanzar importa wake_nucleo
                puerto = _puerto(entry, root, db_path=db_path)
            estado = "vivo" if puerto.activas(root, [entry]) else "terminal"
        except Exception:
            return "desconocido"  # sin puerto que responda, no se inventa vida
    return estado


def vivo_para(estado: str, cupo: bool) -> bool:
    """Politica fail-closed unica: `desconocido` cuenta solo para el cupo."""
    return estado == "vivo" or (cupo and estado == "desconocido")


def _nombre_proyecto(gestion: str) -> str:
    """Nombre corto de la gestión para el motivo (`costos-gestion` → `costos`)."""
    return os.path.basename(os.path.realpath(gestion)).removesuffix("-gestion")


def vivos_en(root: str, *, estado_pedido=None, vivo_para=None,
             db_path: str | None = None, puerto=None) -> tuple[int, list[dict]]:
    """Vivos de un buzón con el predicado de hoy, más las reservas sin session.

    Unico conteo del cupo: `estado_pedido`/`vivo_para` (fail-closed) sobre los
    `launch_records` y los `.json.claim` aún no logueados, igual que el
    lanzador. Los `.json` en cola NO son vivos: no reservan cupo hasta claiming.
    """
    estado_pedido = estado_pedido or globals()["estado_pedido"]
    vivo_para = vivo_para or globals()["vivo_para"]
    registros = inbox.launch_records(root)
    ids = {e.get("id") for e in registros}
    # ESTADO-UNA-LECTURA: una sola apertura de la cola del gate por pasada,
    # compartida por todos los pedidos; el predicado no la vuelve a abrir.
    try:
        import gate_cola  # perezoso: la cola no se abre en el camino terminal
        pedidos = gate_cola._leer(os.path.dirname(os.path.abspath(root)))
    except Exception:
        pedidos = []
    kw = {}
    if db_path is not None:
        kw["db_path"] = db_path
    if puerto is not None:
        kw["puerto"] = puerto
    activos = [e for e in registros
               if vivo_para(estado_pedido(e, root, pedidos=pedidos, **kw), cupo=True)]
    for path in glob.glob(os.path.join(root, ".lanzar", "*.json.claim")):
        pid = os.path.basename(path)[:-len(".json.claim")]
        if pid in ids:
            continue
        try:
            with open(path, encoding="utf-8") as f:
                activos.append(json.load(f))
        except (OSError, ValueError):
            continue
    return len(activos), activos


def _tiene_demanda(gestion: str) -> bool:
    """Demanda real: un ticket lanzable salvo por el cupo, desde la única lista.

    Misma evaluación que `lanzables`, sin el cupo: no lee filas crudas ni llama
    a `puede_lanzar` (CUPO-DEMANDA-REAL).
    """
    from lanzables import _evaluar_sin_cupo  # perezoso: lanzables importa el núcleo
    return any(f["motivo"] is None for f in _evaluar_sin_cupo(gestion))


def puede_lanzar(gestion: str, *, tope=None, estado_pedido=None, vivo_para=None,
                 gestiones=None, tiene_demanda=None, vivos_local=None,
                 db_path: str | None = None, puerto=None) -> tuple[bool, str | None]:
    """`(puede, motivo)`: tope de máquina y parte justa por proyecto.

    El cupo que otro no usa se presta; nunca se mata a un dev vivo para
    devolverlo. Sin registro para este proyecto rige N = 1. Los parámetros
    son dobles para los candados.
    """
    estado_pedido = estado_pedido or globals()["estado_pedido"]
    vivo_para = vivo_para or globals()["vivo_para"]
    tiene_demanda = tiene_demanda or _tiene_demanda
    tope = umbrales.cupo_maquina if tope is None else tope
    if gestiones is None:
        try:
            import proyectos  # perezoso: el registro lo instaló FONDO-UNICO fase 1
            gestiones = proyectos.gestiones()
        except Exception:
            gestiones = []
    gestiones = [os.path.realpath(g) for g in gestiones]
    yo = os.path.realpath(gestion)
    if yo not in gestiones:
        gestiones = [yo]  # sin registro para este proyecto: N = 1, conducta de hoy
    parte = tope / len(gestiones)
    conteo = {g: vivos_en(os.path.join(g, "inbox"), estado_pedido=estado_pedido,
                          vivo_para=vivo_para, db_path=db_path, puerto=puerto)[0]
              for g in gestiones}
    # El lanzador ya hizo este conteo para su log: lo reutiliza, no cuenta dos veces.
    if vivos_local is not None:
        conteo[yo] = vivos_local
    total = sum(conteo.values())
    if total >= tope:
        return False, f"sin cupo de máquina ({total}/{tope})"
    propios = conteo[yo]
    if propios < parte:
        return True, None
    for otra in gestiones:
        if otra == yo:
            continue
        if conteo[otra] < parte and tiene_demanda(otra):
            return False, (f"parte justa llena ({propios:g}/{parte:g}) y "
                           f"{_nombre_proyecto(otra)} espera")
    return True, None


def devs_sin_entregar(root: str, harness: str) -> list[dict]:
    """Pedidos VIVOS de este harness al agotarse la cuota (criterio unico)."""
    out = []
    for entry in inbox.launch_records(root):
        # Sin campo harness no sabemos de cuál es (candado HARNESS-PUERTO).
        if entry.get("harness") != harness or not entry.get("session"):
            continue
        if vivo_para(estado_pedido(entry, root), cupo=False):
            out.append(entry)
    return out


def texto_aviso_cuota(harness: str, hasta, sesiones) -> str:
    """El unico texto del aviso; no trae lenguaje de ningun proveedor."""
    hora = hasta.isoformat(timespec="seconds")
    ids = ", ".join(s for s in sesiones if s) or "(ninguno)"
    return (f"[aviso] cuota de {harness} agotada; se reanuda {hora}; "
            f"{len(list(sesiones))} devs murieron sin entregar: {ids}")


def atender_cuota(root: str, harness: str, reanudar, sesiones=None,
                  ahora=None, enviar=None) -> bool:
    """Escribe la marca y avisa una sola vez; True si creo la marca."""
    enviar = enviar or inbox.send
    with inbox.launch_lock(root):
        ruta = ruta_cuota(root, harness)
        if os.path.exists(ruta):
            return False  # dos turnos fallidos, un solo aviso
        ids = list(sesiones) if sesiones is not None else [
            e["session"] for e in devs_sin_entregar(root, harness)]
        marca = {"harness": harness, "hasta": reanudar.isoformat(), "sesiones": ids}
        with open(ruta, "w", encoding="utf-8") as f:
            json.dump(marca, f, ensure_ascii=False)
        texto = texto_aviso_cuota(harness, reanudar, ids)
        for dest in (al_dueno.asistente(root), roles.po()):
            try:
                enviar(root, dest, "cuota", texto)
            except Exception:
                pass  # la marca ya impide reenviar: un solo aviso por episodio
        return True


def saltar_cuota(root: str, buzon: str, harness: str, ahora=None):
    """Si la cuota sigue agotada, anota el motivo en el log y devuelve la hora.

    Nunca escribe al buzón: el aviso ya salio en `atender_cuota`. Solo una linea
    por episodio, aunque el tick mire varios buzones del mismo harness.
    """
    hasta = cuota_hasta(root, harness, ahora)
    if hasta is None:
        return None
    clave = (os.path.abspath(root), harness, hasta.isoformat())
    if clave not in _CUOTA_ANOTADA:
        _CUOTA_ANOTADA.add(clave)
        log(root, buzon, f"cuota {harness} agotada hasta "
                         f"{hasta.isoformat(timespec='seconds')}: se omite el harness")
    return hasta


# -- REAP: cursor por buzón, lectura incremental y registro (P1) ----------------
# Política del núcleo; el adapter solo entrega la base y el trabajo a correr.
REAP_DIR = ".sesiones"
REAP_JSONL = "reap.jsonl"
REAP_CURSOR = "reap-cursor.json"


def _ruta_reap(root: str, nombre: str) -> str:
    """`<gestion>/.sesiones/<nombre>`; root siempre es `<gestion>/inbox`."""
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
    """Última fila real de reap.jsonl de este buzón."""
    try:
        with open(_ruta_reap(root, REAP_JSONL), encoding="utf-8") as f:
            filas = [json.loads(linea) for linea in f if linea.strip()]
    except (OSError, ValueError):
        return None
    for fila in reversed(filas):
        if isinstance(fila, dict) and fila.get("buzon") == buzon:
            return fila
    return None


def _reap_debe_correr(root: str, ahora: float | None = None,
                      intervalo: float | None = None) -> bool:
    ahora = time.time() if ahora is None else ahora
    intervalo = umbrales.reap_intervalo_s if intervalo is None else intervalo
    ultima = _reap_ultima(root, os.path.abspath(root))
    return ultima is None or (ahora - float(ultima.get("ts", 0))) >= intervalo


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
    """Ex-PMs que el reap todavía puede borrar (relevo en registro o log)."""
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


def ciclo_incremental(repo: str, root: str, correr, candidatas_fn,
                      en_seco: bool = False, ahora: float | None = None,
                      registrar=None, avisar=None) -> dict:
    """Una pasada: cursor, selección que entrega el adapter, registro y aviso."""
    import barrido  # perezoso: barrido importa wake_nucleo
    t0 = time.monotonic()
    ahora_s = time.time() if ahora is None else ahora
    u = umbrales.leer(root)
    buzon = os.path.abspath(root)
    cursor = _cursor_leer(root).get(buzon, 0)
    candidatas, max_upd = candidatas_fn(
        cursor, ahora_s * umbrales.MS_POR_SEG,
        u["inactividad_min"] * umbrales.SEG_POR_MIN * umbrales.MS_POR_SEG)
    barrido.CANDIDATAS_REAP[root] = candidatas
    aviso = None
    try:
        correr()
    finally:
        barrido.CANDIDATAS_REAP.pop(root, None)
    duracion = time.monotonic() - t0
    if not en_seco:
        todos = _cursor_leer(root)
        todos[buzon] = max_upd
        _cursor_guardar(root, todos)
        (registrar or _reap_registrar)(root, repo, duracion, len(candidatas), ahora_s)
        aviso = (avisar or barrido.avisar_reap_lento)(
            root, duracion, umbrales.reap_alarma_s, buzon=os.path.basename(root))
        if aviso:
            log(root, "reap", aviso)
    return {"duracion_s": duracion, "sesiones": len(candidatas), "aviso": aviso}


def evidencia_entrega(sid: str, ticket: str | None, repo: str, root: str,
                      tiene_inbox_send) -> bool:
    """Entrega verificable: mensaje al PM, fila reported o artefacto esperado."""
    if not ticket or ticket == "?":
        return bool(tiene_inbox_send())
    if tiene_inbox_send() or _is_reported(ticket, repo):
        return True
    exp = _load_log_expected(root).get(sid)
    if exp and _expected_exists(exp, repo):
        return True
    gr = gestion.raiz_gestion(repo)
    return any(glob.glob(os.path.join(gr, "epic-*", "reports", f"{ticket}.{ext}"))
               for ext in ("md", "*"))


# -- DISPATCH: quién recibe y cuándo, sin conocer el harness (P1) -------------
def dispatch(root: str, pm: str, sid: str, text: str, *, encontrar, ocupada,
             enviar, preparar=None, registrar=None) -> bool:
    """Un turno por destinatario; el adapter entrega encontrar/ocupada/enviar."""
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
    """Al llegar la hora: borra la marca y reencola SOLO `marca["sesiones"]`.

    La lista se lee de la marca ANTES de borrarla; nunca se recalcula quién
    murió (R2/M-3103). Así un pedido que mientras tanto terminó no revive y una
    segunda llamada no reencola nada (exactamente una vez). Devuelve los ids de
    pedido reencolados.
    """
    ahora = ahora or datetime.datetime.now().astimezone()
    with inbox.launch_lock(root):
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
        os.remove(ruta)
        qdir = os.path.join(root, ".lanzar")
        stamp = ahora.strftime("%Y%m%d%H%M%S")
        # Índice acotado a las sesiones guardadas: no se vuelve a aplicar el
        # criterio de vida, solo se buscan los registros de ESA lista exacta.
        buscadas = set(sesiones)
        por_sesion = {e["session"]: e for e in inbox.launch_records(root)
                      if e.get("session") in buscadas}
        reencolados = []
        vistos = set()
        for sid in sesiones:
            if sid in vistos:
                continue
            vistos.add(sid)
            entry = por_sesion.get(sid)
            if entry is None:
                continue
            pid = f"{entry['ticket']}--{entry.get('pm') or 'PO'}--{stamp}-cuota-{entry['id']}"
            datos = {k: v for k, v in entry.items() if not k.startswith("_")}
            datos.update(id=pid, status="pending", retry=True,
                         cuota_reencolado=entry["id"])
            datos.pop("session", None)
            inbox.write_request(os.path.join(qdir, pid + ".json"), datos)
            reencolados.append(entry["id"])
        log(root, "cuota", f"reanudado {harness}; reencolados {len(reencolados)}")
        return reencolados
