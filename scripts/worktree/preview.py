#!/usr/bin/env python3
"""Previews de entregas (preparar, registrar, detener)."""
from __future__ import annotations

from core import main as refmain
from pathlib import Path
from datetime import datetime
from urllib.parse import urljoin
import json
import os
import re
import subprocess
import time
from worktree.state import _clean, _commit, _entry, _estado, _gitdir, git, metadata, receipt, recibos as leer_recibos
from worktree.register import _pedido_de_pr, _preview_pr
from messaging.store import proyectar_recibo
from core import rust_puente


def _proceso(op: str, **campos) -> dict:
    """`relay request preview`: identity, listeners and the stop live in Rust (RUST-66)."""
    res = rust_puente.llamar("request preview", {"op": f"preview.{op}", **campos})
    if "error" in res:
        raise ValueError(res["error"])
    return res


def _identidad(pid):
    return _proceso("identidad", pid=pid)["identidad"]


def _escuchas(port) -> set:
    return set(_proceso("escuchas", puerto=port)["pids"])


def _loopback(pid, port) -> bool:
    return _proceso("loopback", pid=pid, puerto=port)["loopback"]


def _misma(observado, esperado) -> bool:
    return _proceso("misma", observado=observado, esperado=esperado)["misma"]


def _viva(previo) -> bool:
    return _proceso("viva", preview=previo)["viva"]


def detener(previo) -> None:
    """Baja el preview registrado solo si su identidad sigue siendo la misma."""
    _proceso("detener", preview=previo)



def _preview_directory(entry, directory, commit):
    cwd = str(Path(directory).resolve())
    if not Path(cwd).is_dir():
        raise ValueError("no existe el worktree para el preview")
    def common(repo):
        # `--git-common-dir` se imprime respecto del worktree desde el que se
        # pregunta: sin el toplevel, un proyecto indicado como subdirectorio (o
        # vía symlink) parecía un repositorio distinto del que creó el preview.
        top = git(repo, "rev-parse", "--show-toplevel")
        return (Path(top) / git(top, "rev-parse", "--git-common-dir")).resolve()
    # Un SHA abreviado con el que se pidió el preview denomina el mismo HEAD;
    # compararlo como texto lo rechazaba aunque el worktree fuera el creado.
    esperado = git(entry["project"], "rev-parse", f"{commit}^{{commit}}")
    if common(cwd) != common(entry["project"]) or git(cwd, "rev-parse", "HEAD") != esperado:
        raise ValueError("preview no corresponde al repositorio y SHA revisado")
    if cwd != str(Path(entry["directory"]).resolve()):
        if not _gitdir(cwd) or metadata(cwd) or git(cwd, "rev-parse", "--abbrev-ref", "HEAD") != "HEAD":
            raise ValueError("preview adicional debe ser un worktree detached dedicado")
    _clean(cwd)
    return cwd



def prepare_preview(root, request_id, pr, port, directory, sha, pr_branch=None):
    """Decide si se reutiliza un preview o si el PO puede arrancarlo, sin mutar el recibo."""
    entry = _entry(root, request_id)
    data = json.loads(receipt(root, request_id).read_text())
    observed = _preview_pr(entry, data, pr, pr_branch, require_open=True)
    commit = observed["pr_head"]
    if sha is not None and _commit(entry["project"], sha) != commit:
        raise ValueError("preview obsoleto: SHA distinto del head real del PR")
    preview = data.get("preview")
    if preview:
        if (preview.get("sha") != commit or not _viva(preview)
                or _escuchas(preview["port"]) != {preview["pid"]}
                or not _loopback(preview["pid"], preview["port"])):
            raise ValueError("preview registrado obsoleto o no disponible; coordina su cierre con el PO")
        _preview_directory(entry, preview["cwd"], commit)
        return {"accion": "reutilizar", **observed, **preview,
                "url": f"http://localhost:{preview['port']}"}
    if "preview" in data:
        raise ValueError("el PO ya registró --sin-preview para este pedido")
    cwd = _preview_directory(entry, directory or entry["directory"], commit)
    if port is None:
        raise ValueError("indica --puerto para comprobar que está libre antes de arrancar")
    if _escuchas(port):
        raise ValueError("el puerto solicitado ya tiene un listener")
    return {"accion": "arrancar", **observed, "cwd": cwd, "sha": commit,
            "port": port, "host": "127.0.0.1", "url": f"http://127.0.0.1:{port}"}



def _preview_vigente(previo: dict | None, pr_head: str) -> bool:
    """Vigente = sirve el head actual del PR y su proceso sigue vivo. Solo ese no se pisa;
    uno obsoleto bloqueaba el preview nuevo sin forma de limpiarlo (2026-11-17, M-538)."""
    if not previo or previo.get("sha") != pr_head:
        return False
    try:
        return _misma(_identidad(previo.get("pid")), previo)
    except ValueError:
        return True  # proceso no observable: ante la duda, vigente



def register_preview(root: str, request_id: str, pr: int | None, pid: int | None, port: int | None,
                     directory: str | None, sha: str | None, pr_branch: str | None = None) -> dict:
    previo = json.loads(receipt(root, request_id).read_text())
    entrada = _entry(root, request_id)
    # GATE-FUERA-CANDADO: la observación del PR (red: gh) y la validación del
    # preview corren fuera del candado; el único escritor relee antes de grabar.
    observed_pr = _preview_pr(entrada, previo, pr, pr_branch,
                              require_open=pid is not None and "preview" not in previo)
    data = dict(previo)
    preview = None
    if pid is not None:
        if directory is None or port is None or sha is None:
            raise ValueError("preview requiere PID, puerto, directorio y SHA revisado")
        observed = _identidad(pid)
        cwd = str(Path(directory).resolve())
        commit = _commit(entrada["project"], sha)
        if commit != observed_pr["pr_head"]:
            raise ValueError("preview obsoleto: SHA distinto del head real del PR")
        if not observed or observed["cwd"] != cwd or _escuchas(port) != {pid}:
            raise ValueError("PID, cwd y listener no corresponden al preview")
        _preview_directory(entrada, cwd, commit)
        preview = dict(observed, port=port, sha=commit)
        if _misma(data.get("preview"), preview):
            preview["started"] = data["preview"]["started"]
    if "preview" in data and data["preview"] != preview and _preview_vigente(data["preview"], observed_pr["pr_head"]):
        raise ValueError("ya existe un registro de preview vigente distinto; no se sobrescribe")
    if preview and data.get("preview") != preview and not _loopback(pid, port):
        raise ValueError("el preview debe escuchar solo en loopback")
    cambios = dict(observed_pr, preview=preview, preview_current=bool(preview))
    return proyectar_recibo(root, request_id, _esperado=previo, _cambio=(
        "el pedido cambió durante la observación del PR; repite registrar-preview; no se registra"), **cambios)



def _puerto_libre(desde: int = 3100, hasta: int = 3199) -> int:
    import socket
    for port in range(desde, hasta + 1):
        if _escuchas(port):
            continue
        with socket.socket() as s:
            try:
                s.bind(("127.0.0.1", port))
            except OSError:
                continue
        return port
    raise ValueError(f"sin puerto libre entre {desde} y {hasta}")



TOPE_SERVIDORES = 5  # el mismo tope que TOPE_SERVIDORES de adapters/opencode/guard.js



def _servidores_next() -> list[str]:
    """Listeners TCP cuyo proceso es next; el guard no ve este arranque porque no es `next dev`."""
    pids, pid = set(), None
    for line in subprocess.run(["lsof", "-nP", "-iTCP", "-sTCP:LISTEN", "-Fp"],
                               capture_output=True, text=True).stdout.splitlines():
        if line.startswith("p"):
            pids.add(line[1:])
    vivos = []
    for pid in sorted(pids):
        command = subprocess.run(["ps", "-o", "command=", "-p", pid], capture_output=True, text=True).stdout
        if re.search(r"\bnext\b", command):
            vivos.append(pid)
    return vivos



def _directorio_preview(entry: dict, commit: str) -> str:
    """El worktree del pedido si está en el head del PR; si no, uno detached dedicado."""
    import core.config as gestion
    directory = entry["directory"]
    if git(directory, "rev-parse", "HEAD") != commit:
        directory = entry["directory"] + "--preview"
        if not Path(directory).exists():
            git(entry["project"], "worktree", "add", "--detach", directory, commit)
    _estado(entry["project"], directory)
    for name in gestion.preview_env(entry["project"]):
        source, target = Path(entry["project"], name), Path(directory, name)
        if source.is_file() and not target.exists() and not target.is_symlink():
            target.symlink_to(source)
    return directory



def _responde(url: str) -> tuple[int, str] | None:
    import urllib.error
    import urllib.request
    class SinRedireccion(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *args, **kwargs):
            return None
    try:
        r = urllib.request.build_opener(SinRedireccion).open(url, timeout=10)
        return r.status, ""
    except urllib.error.HTTPError as exc:
        return exc.code, exc.headers.get("Location") or ""
    except (urllib.error.URLError, OSError):
        return None



def preview(root: str, request_id: str | None, pr: int | None, espera: float = 120) -> dict:
    """Levanta y registra el preview de una entrega en un comando (dueño, 2026-11-13).

    Reemplaza la secuencia a mano del PO (worktree, .env, next dev, sleep, curl, lsof,
    registrar-preview): reutiliza el registrado si sigue vivo; si no, arranca en el head del
    PR en un puerto libre de loopback, espera hasta `espera` s a que la portada responda sin
    5xx ni redirección a login, y lo registra. Si no queda listo, baja lo que arrancó.
    """
    import signal
    if request_id is None:
        if pr is None:
            raise ValueError("indica --pedido o --pr")
        request_id = _pedido_de_pr(root, pr)
    entry = _entry(root, request_id)
    data = json.loads(receipt(root, request_id).read_text())
    if data.get("preview"):
        return prepare_preview(root, request_id, pr, None, None, None)
    commit = _preview_pr(entry, data, pr, None, require_open=True)["pr_head"]
    vivos = _servidores_next()
    if len(vivos) >= TOPE_SERVIDORES:
        raise ValueError(f"tope-servidores: ya hay {len(vivos)} servidores next (pids {', '.join(vivos)}); "
                         "baja uno que sobre con detener-preview")
    directory = _directorio_preview(entry, commit)
    port = _puerto_libre()
    plan = prepare_preview(root, request_id, pr, port, directory, commit)
    log = receipt(root, request_id).with_suffix(".preview.log")
    with open(log, "ab") as out:
        proc = subprocess.Popen(["npx", "next", "dev", "--hostname", "127.0.0.1", "--port", str(port)],
                                cwd=directory, stdout=out, stderr=subprocess.STDOUT,
                                stdin=subprocess.DEVNULL, start_new_session=True)
    url = f"http://127.0.0.1:{port}/"
    deadline, motivo = time.monotonic() + espera, f"no respondió en {espera:.0f} s"
    try:
        while time.monotonic() < deadline:
            if proc.poll() is not None:
                motivo = f"next terminó con código {proc.returncode}"
                break
            owners = _escuchas(port)
            answer = _responde(url) if len(owners) == 1 else None
            if answer and answer[0] >= 500:
                motivo = f"la portada respondió {answer[0]}"
                break
            login = None
            if answer and re.search(r"login|sign-?in|ingresar", answer[1], re.I):
                ruta = urljoin(url, answer[1])
                estado_login = _responde(ruta)
                if not estado_login or estado_login[0] >= 500:
                    motivo = (f"la ruta de login respondió {estado_login[0]}" if estado_login
                              else f"la portada redirige a login ({answer[1]})")
                    break
                login = ruta
            if answer:
                result = register_preview(root, request_id, pr, owners.pop(), port, directory, commit)
                return {**result, "accion": "arrancado",
                        "url": login or f"http://localhost:{port}",
                        "estado_portada": "login" if login else answer[0],
                        **({"url_login": login} if login else {}),
                        "log": str(log)}
            time.sleep(1)
    except ValueError as exc:
        motivo = str(exc)
    try:
        os.killpg(proc.pid, signal.SIGTERM)
        proc.wait(timeout=10)
    except (ProcessLookupError, subprocess.TimeoutExpired):
        pass
    tail = log.read_text(errors="replace").splitlines()[-8:]
    raise ValueError(f"preview no quedó listo: {motivo}; proceso bajado. Log {log}:\n" + "\n".join(tail))



def _entrega_integrada(data: dict) -> bool:
    """El commit de la entrega ya está en origin/main (el merge entró tras registrar)."""
    project, commit = data.get("project"), data.get("commit")
    if not project or not commit:
        return False
    try:
        git(project, "merge-base", "--is-ancestor", commit, refmain.REF)
        return True
    except (ValueError, OSError):
        return False


def stop_preview(root: str, pid: int, port: int, motivo: str, por: str) -> dict:
    """Baja un servidor next de cualquier sesión (dueño, 2026-11-12: «permite que entre devs puedan
    botarlos, pero debe haber un registro de porqué»; también PM y PO). El guard pone un tope de
    servidores en la máquina y bloquea kill sobre next dev: esta es la vía para liberar un cupo.
    Nunca baja el del checkout principal (el localhost del dueño) ni el preview de una entrega
    abierta (ese lo apaga cerrar). Cada detención queda en <inbox>/.servidores.log."""
    import messaging.mailbox as inbox
    if not (motivo or "").strip() or not (por or "").strip():
        raise ValueError("detener-preview exige --motivo y --por no vacíos")
    observed = _identidad(pid)
    if not observed:
        raise ValueError("el PID ya no existe; no hay nada que apagar")
    if _escuchas(port) != {pid}:
        raise ValueError("el PID no es el único listener del puerto")
    command = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
    if "next" not in command:
        raise ValueError("solo se baja un servidor next")
    cwd = observed["cwd"]
    principal = subprocess.run(["git", "-C", cwd, "rev-parse", "--path-format=absolute", "--git-dir",
                                "--git-common-dir"], capture_output=True, text=True).stdout.split()
    if len(principal) == 2 and principal[0] == principal[1]:
        raise ValueError("es el checkout principal: ese localhost es del dueño")
    for _pid, data, _ in leer_recibos(root):
        if (data.get("preview") or {}).get("pid") == pid and data.get("status") in ("delivered", "verified"):
            if not _entrega_integrada(data):
                raise ValueError(f"preview registrado en la entrega abierta {data.get('id')}; se apaga con cerrar")
    detener(dict(observed, port=port))
    row = {"fecha": datetime.now().astimezone().isoformat(timespec="seconds"), "por": por.strip(),
           "pid": pid, "puerto": port, "cwd": cwd, "comando": command.strip()[:200], "motivo": motivo.strip()}
    with open(Path(root, ".servidores.log"), "a", encoding="utf-8") as log:
        log.write(json.dumps(row, ensure_ascii=False) + "\n")
    return {"detenido": pid, "puerto": port, "cwd": cwd}
