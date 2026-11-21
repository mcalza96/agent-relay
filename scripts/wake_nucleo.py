"""Nucleo agnostico del wake: lo que no toca el harness (paso 1 WAKE-NUCLEO).

Movimiento puro desde `adapters/opencode/wake.py` (decision
`decisiones/wake-agnostico-2026-11-21.md`, paso 1): log, filas de logs,
identidad de tickets, carga de logs esperados, etiquetas y plist del
barrido, pty, candado anti-solape y utilidades de repo/buzon. Sin
cambio de conducta: el driver opencode importa de aqui y sigue
funcionando igual. No menciona el harness opencode: ni su base de sesiones,
ni su CLI, ni la variable de entorno de su base.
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
import sys
import time
from pathlib import Path

import despertar_nucleo as nucleo  # noqa: E402
import gestion  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402

BARRIDO_INTERVALO_S = 300

BLOQUEO_LOG = ".wake-bloqueos.log"

VIGILANTE_LOG = ".vigilante-turnos.log"

PTY_PATRON = "opencode-pty daemon"
PTY_TOPE_ZOMBIS = 800
PTY_TOPE_BLOQUEO = 1800
PTY_LOG = ".zombis-pty.log"
PTY_AVISO = ".zombis-pty-avisado"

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
    if pm == "PO" or not pm_sessions.managed(pm):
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
                inbox.send(root, "PO", "wake", f"[bloqueo] {pm} {m.id} {reason} ({m.sent}). "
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
    """--sweep and --reap take the app repo, never the mailbox: the mailbox may live in another repo
    (.scrum.toml), and from it there is no way back to the app whose commits and worktrees they check.
    2026-11-05: with the mailbox in portafolio-gestion, the candado alarm looked for app commits there
    and stayed silent, and the reap looked at the worktrees of the gestion repo."""
    repo = os.path.abspath(arg)
    if not os.path.exists(os.path.join(repo, ".git")):
        raise SystemExit(f"{arg}: not a repo (no .git); --sweep and --reap take the app repo")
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

def _pty_daemons(patron: str = PTY_PATRON, lineas=None,
                 yo: int | None = None) -> list[int]:
    """Pids cuyo comando contiene el patron. claude M-2 usa `pgrep -f`, pero
    verificado en runtime 2026-11-20: pgrep no ve al daemon desde un hijo
    suyo (excluye ancestros; el --reap tambien se corre a mano desde un
    shell pty), mientras `ps` lo ve desde cualquier contexto. Se excluye la
    propia cadena de ancestros (la proteccion que pgrep trae de fabrica):
    un shell que menciona al patron no es el daemon."""
    if lineas is None:
        r = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,command="],
                           capture_output=True, text=True)
        lineas = r.stdout.splitlines()
    if yo is None:
        yo = os.getpid()
    ppid_de: dict[int, int] = {}
    candidatos: list[int] = []
    for ln in lineas:
        partes = ln.split(None, 2)
        if len(partes) != 3:
            continue
        try:
            pid, ppid = int(partes[0]), int(partes[1])
        except ValueError:
            continue
        ppid_de[pid] = ppid
        if patron in partes[2]:
            candidatos.append(pid)
    ancestros = set()
    p = yo
    while p in ppid_de and p not in ancestros:
        ancestros.add(p)
        p = ppid_de[p]
    return [pid for pid in candidatos if pid not in ancestros]

def _pty_hijos(pid: int, lineas=None) -> tuple[int, int]:
    """(zombis, vivos) hijos directos del daemon: STAT con Z vs sin Z, con
    `ps -A -o ppid=,stat=` (metodo exacto de claude M-2). Los nietos no
    cuentan. «Trabajo vivo» = vivos > 0: cualquier comando pty en curso."""
    if lineas is None:
        r = subprocess.run(["ps", "-A", "-o", "ppid=,stat="],
                           capture_output=True, text=True)
        lineas = r.stdout.splitlines()
    zombis = vivos = 0
    for ln in lineas:
        partes = ln.split()
        if len(partes) != 2:
            continue
        try:
            ppid = int(partes[0])
        except ValueError:
            continue
        if ppid != pid:
            continue
        if "Z" in partes[1]:
            zombis += 1
        else:
            vivos += 1
    return zombis, vivos

def _pty_muerto(pid: int) -> bool:
    """El daemon ya no corre: desaparecio o quedo zombi (un zombi no ejecuta
    nada y sus hijos ya fueron readoptados). Solo lectura."""
    r = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)],
                       capture_output=True, text=True)
    estado = (r.stdout or "").strip()
    return not estado or "Z" in estado

def _pty_anotar(root: str, estado: str, pid: int, zombis: int, vivos: int) -> None:
    """Una linea en UTC por cambio de estado (claude M-1: sin el ruido de
    anotar cada chequeo)."""
    ts = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    with open(os.path.join(root, PTY_LOG), "a", encoding="utf-8") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.write(f"{ts} {estado} pid={pid} zombis={zombis} vivos={vivos}\n")

def _pty_ultimo_estado(root: str, pid: int) -> str | None:
    """Ultimo estado anotado para este pid, o None si nunca supero el umbral."""
    try:
        with open(os.path.join(root, PTY_LOG), encoding="utf-8") as f:
            lineas = f.readlines()
    except FileNotFoundError:
        return None
    marca = f"pid={pid}"
    for ln in reversed(lineas):
        partes = ln.split()
        if len(partes) >= 2 and marca in partes[2:]:
            return partes[1]
    return None

def _pty_terminar(pid: int) -> bool:
    """SIGTERM y espera; SIGKILL si sigue vivo (claude usa solo TERM; el KILL
    es respaldo para garantizar que los zombis se recogen). True si el
    daemon ya no corre por accion nuestra. Solo toca el pid dado."""
    if _pty_muerto(pid):
        return False  # murio solo: no lo reiniciamos nosotros
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        return True
    except (PermissionError, OSError):
        return False
    fin = time.monotonic() + 5.0
    while time.monotonic() < fin:
        if _pty_muerto(pid):
            return True
        time.sleep(0.2)
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        return True
    except (PermissionError, OSError):
        return False
    fin = time.monotonic() + 5.0
    while time.monotonic() < fin:
        if _pty_muerto(pid):
            return True
        time.sleep(0.2)
    return False

def _pty_avisar_po(root: str, pid: int, texto: str, en_seco: bool) -> str:
    """Un solo [bloqueo] al PO por pid (marca con el pid: un daemon nuevo
    rearma el aviso). En seco solo lo anuncia."""
    marca = os.path.join(root, PTY_AVISO)
    try:
        with open(marca, encoding="utf-8") as f:
            avisado = f.read().strip()
    except FileNotFoundError:
        avisado = ""
    if avisado == str(pid):
        return ""
    if en_seco:
        return f"pty {pid}: bloquearia al PO ({texto})"
    inbox.send(root, "PO", "vigilante", f"[bloqueo] pty {pid}: {texto}. "
               "El daemon no se puede reiniciar solo: revisa la maquina.")
    with open(marca, "w", encoding="utf-8") as f:
        f.write(str(pid) + "\n")
    return f"pty {pid}: [bloqueo] al PO ({texto})"

def vigilar_pty(repo: str, en_seco: bool = False, descubrir=None, contar=None,
                dormir=None, espera_s: float = 5.0,
                tope_espera_s: float = 45.0,
                tope_zombis: int = PTY_TOPE_ZOMBIS,
                tope_bloqueo: int = PTY_TOPE_BLOQUEO) -> list[str]:
    """Reinicia el daemon opencode-pty solo sin trabajo vivo (regla claude
    M-1/M-2). Por cada daemon con >=800 zombis: sin hijos vivos lo termina
    (los zombis se recogen al morir el padre); con vivos espera la ventana
    (cada 5 s, acotado a tope_espera_s para no trabar el --reap) y si no
    llega no lo toca; a >=1800 con vivos, un [bloqueo] al PO. Solo anota
    cambios de estado en .zombis-pty.log (UTC). En seco no mata, no anota
    ni avisa."""
    root = gestion.inbox_root(repo)
    if descubrir is None:
        descubrir = _pty_daemons
    if contar is None:
        contar = _pty_hijos
    if dormir is None:
        dormir = time.sleep
    lines: list[str] = []
    for pid in descubrir():
        zombis, vivos = contar(pid)
        if zombis < tope_zombis:
            continue
        if vivos > 0:
            if not en_seco and tope_espera_s > 0:
                fin = time.monotonic() + tope_espera_s
                while vivos > 0 and time.monotonic() < fin:
                    dormir(espera_s)
                    zombis, vivos = contar(pid)
            if vivos > 0:
                if _pty_ultimo_estado(root, pid) != "espera":
                    if not en_seco:
                        _pty_anotar(root, "espera", pid, zombis, vivos)
                    lines.append(f"pty {pid}: {zombis} zombis pero {vivos} vivos,"
                                 " sin reinicio (espera)")
                if zombis >= tope_bloqueo:
                    aviso = _pty_avisar_po(
                        root, pid, f"{zombis} zombis con {vivos} vivos", en_seco)
                    if aviso:
                        lines.append(aviso)
                continue
        if en_seco:
            lines.append(f"pty {pid}: reiniciaria ({zombis} zombis, sin trabajo vivo)")
            continue
        if _pty_terminar(pid):
            _pty_anotar(root, "reinicio", pid, zombis, vivos)
            lines.append(f"pty {pid}: reiniciado ({zombis} zombis, sin trabajo vivo)")
        elif _pty_muerto(pid):
            _pty_anotar(root, "externo", pid, zombis, vivos)
            lines.append(f"pty {pid}: murio solo, nada que reiniciar")
        else:
            _pty_anotar(root, "fallo", pid, zombis, vivos)
            lines.append(f"pty {pid}: no murio con TERM/KILL")
            aviso = _pty_avisar_po(root, pid, "no muere con TERM/KILL", en_seco)
            if aviso:
                lines.append(aviso)
    return lines

def _lanzar_sids(root: str) -> set[str]:
    """Sesiones que lanzar.py registró en inbox/.lanzar/log."""
    try:
        return _load_log_sids(root) | {e.get("session") for e in inbox.launch_records(root)
                                                     if e.get("session")}
    except Exception:
        return set()

def etiqueta_barrido(repo: str) -> str:
    """Etiqueta launchd del job de barrido de un proyecto (alcance 3).

    Igual forma que el job operativo (`cl.jitdata.<repo>.sweep`): el nombre
    del repo saneado, sin espacios que rompan `launchctl`.
    """
    nombre = re.sub(r"[^A-Za-z0-9_.-]", "-", os.path.basename(os.path.abspath(repo)))
    return f"cl.jitdata.{nombre}.sweep"

def texto_plist_barrido(repo: str, wake_py: str | None = None,
                        python: str | None = None, casa: str | None = None) -> str:
    """Texto del plist launchd que corre `wake.py --sweep <repo>` cada 300 s.

    Puro (sin escribir ni cargar nada): `instala_barrido` lo deja en
    ~/Library/LaunchAgents para que `relay init` lo deje instalado.
    `casa` es doble para los candados (por defecto, la casa actual).
    """
    repo = os.path.abspath(repo)
    nombre = os.path.basename(repo)
    wake_py = wake_py or os.path.abspath(__file__)
    python = python or sys.executable
    casa = casa or os.path.expanduser(str(Path.home()))
    etiqueta = etiqueta_barrido(repo)
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
\t<key>EnvironmentVariables</key>
\t<dict>
\t\t<key>PATH</key>
\t\t<string>{casa}/.opencode/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
\t</dict>
\t<key>Label</key>
\t<string>{etiqueta}</string>
\t<key>ProgramArguments</key>
\t<array>
\t\t<string>{python}</string>
\t\t<string>{wake_py}</string>
\t\t<string>--sweep</string>
\t\t<string>{repo}</string>
\t</array>
\t<key>RunAtLoad</key>
\t<true/>
\t<key>StandardErrorPath</key>
\t<string>{casa}/Library/Logs/{nombre}-sweep.log</string>
\t<key>StandardOutPath</key>
\t<string>{casa}/Library/Logs/{nombre}-sweep.log</string>
\t<key>StartInterval</key>
\t<integer>{BARRIDO_INTERVALO_S}</integer>
\t<key>WorkingDirectory</key>
\t<string>{repo}</string>
</dict>
</plist>
"""

def instala_barrido(repo: str, agentes: str | None = None,
                     ejecuta=None) -> str:
    """Deja el job de barrido del proyecto instalado (alcance 3: `relay init`).

    Escribe el plist y lo carga con launchd. `agentes` y `ejecuta` son dobles
    para los candados (por defecto, ~/Library/LaunchAgents y launchctl real).
    Devuelve la ruta del plist.
    """
    if ejecuta is None:
        def ejecuta(argv):
            subprocess.run(argv, check=True)
    if agentes is None:
        agentes = os.path.expanduser("~/Library/LaunchAgents")
    os.makedirs(agentes, exist_ok=True)
    destino = os.path.join(agentes, etiqueta_barrido(repo) + ".plist")
    with open(destino, "w", encoding="utf-8") as f:
        f.write(texto_plist_barrido(repo))
    try:
        # El job puede venir ya cargado: el load sobre un job cargado falla.
        # Descargar primero deja la instalación idempotente (instalar dos
        # veces no rompe); si no estaba cargado, la descarga falla y se sigue.
        ejecuta(["launchctl", "unload", "-w", destino])
    except Exception:
        pass
    ejecuta(["launchctl", "load", "-w", destino])
    return destino

def _git_common_dir(repo: str) -> str:
    """El dir git compartido por el repo y todos sus worktrees.

    Si git no lo resuelve, cae a repo/.git: el reap sigue igual.
    """
    try:
        r = subprocess.run(["git", "-C", repo, "rev-parse", "--git-common-dir"],
                           capture_output=True, text=True)
        d = (r.stdout or "").strip()
        if r.returncode == 0 and d:
            return d if os.path.isabs(d) else os.path.normpath(os.path.join(repo, d))
    except Exception:
        pass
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

def worktrees(repo: str) -> list[str]:
    """The repo's other worktrees: a dev launched in one still works for this repo."""
    out = subprocess.run(["git", "-C", repo, "worktree", "list", "--porcelain"],
                         capture_output=True, text=True).stdout
    return [os.path.realpath(line[9:]) for line in out.splitlines()
            if line.startswith("worktree ")][1:]
