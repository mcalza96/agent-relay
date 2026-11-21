#!/usr/bin/env python3
"""Driver Claude Code para despertar sesiones inactivas (EJEC-0D).

Tres operaciones (spec `decisiones/despertar-multi-harness-2026-11-18.md`);
el bucle vive en `scripts/despertar_nucleo.py` y este driver solo le inyecta
estas operaciones. Todo lo que invoca al CLI de Claude o lee su transcript
vive aqui; el nucleo no sabe nada de este harness.

- encontrar_sesion(root, pm) -> id | None: del buzon a la sesion CLI.
- sesion_ocupada(sid) -> bool: True si tiene un turno activo.
- entregar_aviso(root, pm, sid, texto) -> bool: lleva el aviso sin turno
  interactivo; se niega (False) ante ocupada o sesion de la app.

Reglas del dueno (2026-11-18): nunca entregar a una ocupada (interfiere el
turno en curso); espera hasta 10 min y si sigue ocupada deja linea en
`.wakes.log` y abandona (`inbox.py check` atrapa lo no leido). Solo sesiones
CLI: una sesion de la app de escritorio no se despierta por CLI (el turno
cae en una rama muerta que la app no ve y gasta el turno): el driver se niega
y cae a hook + `check` (decision 5).
"""
from __future__ import annotations

import glob
import json
import os
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../scripts"))
import despertar_nucleo as nucleo  # noqa: E402
import inbox  # noqa: E402
import pm_sessions  # noqa: E402
import umbrales  # noqa: E402
import vigilar  # noqa: E402
import wake_nucleo  # noqa: E402

# Turnos nacidos por CLI (`claude -p ... < /dev/null`, 2.1.301): valores
# observados en el `.jsonl` de la sesion desechable b51337f7 (humo EJEC-0D).
# La app de escritorio muestra otros valores (por verificar): ante cualquier
# valor desconocido el driver se niega (solo CLI despierta).
_CLI_ENTRYPOINTS = {"sdk-cli"}
_CLI_TURN_ORIGINS = {"sdk"}
_CLI_PROMPT_SOURCES = {"sdk"}


def claude() -> str:
    return shutil.which("claude") or os.path.expanduser("~/.local/bin/claude")


def dir_proyectos() -> str:
    return os.environ.get("CLAUDE_PROJECTS_DIR",
                           os.path.expanduser("~/.claude/projects"))


def ruta_jsonl(sid: str, base: str | None = None) -> str | None:
    """El transcript `<sid>.jsonl` del CLI, o None si no existe."""
    hits = glob.glob(os.path.join(base or dir_proyectos(), "*", sid + ".jsonl"))
    return hits[0] if hits else None


def entradas(path: str):
    """Entradas del transcript, una por linea (las corruptas se saltan)."""
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                yield json.loads(line)
            except ValueError:
                continue


def ultimo_usuario(path: str) -> dict | None:
    """La ultima entrada `user` que abre un turno (no tool_result ni avisos).

    El CLI intercala `tool_result` y avisos del sistema (`promptSource`
    `system`, p. ej. `<task-notification>` cuando una herramienta de fondo
    termina): ninguno abre un turno y no deciden el origen de la sesion.
    """
    ultimo = None
    for e in entradas(path):
        if e.get("type") != "user":
            continue
        if e.get("promptSource") == "system":
            continue  # aviso del sistema, no un turno nuevo
        msg = e.get("message") or {}
        if isinstance(msg, dict) and msg.get("role") == "user":
            contenido = msg.get("content")
            if isinstance(contenido, list) and contenido and all(
                    isinstance(c, dict) and c.get("type") == "tool_result"
                    for c in contenido):
                continue  # resultado de herramienta, no abre turno
            ultimo = e
    return ultimo


def es_de_app(sid: str, path: str | None = None) -> bool:
    """True si la sesion no es CLI (o no se sabe): no se despierta.

    Mecanismo propuesto: la ultima entrada `user` del transcript dice como
    nacio el turno (`entrypoint` / `turnOrigin` / `promptSource`). Un turno
    CLI muestra sdk-cli/sdk/sdk; cualquier otro valor (o transcript
    ilegible) se trata como app y el driver se niega. Los valores exactos de
    la app estan por verificar (humo EJEC-0D, sin inventar datos).
    """
    path = path if path is not None else ruta_jsonl(sid)
    if path is None:
        return True  # sin transcript no hay prueba de CLI: no se toca
    try:
        ultimo = ultimo_usuario(path)
    except OSError:
        return True
    if not ultimo:
        return True
    return (ultimo.get("entrypoint") not in _CLI_ENTRYPOINTS
            or ultimo.get("turnOrigin") not in _CLI_TURN_ORIGINS
            or ultimo.get("promptSource") not in _CLI_PROMPT_SOURCES)


def _hay_resume_vivo(sid: str) -> bool:
    """True si un `claude --resume <sid>` corre ahora en esta maquina.

    `pgrep -f` mira la linea completa (el sid va en argv). El `[ ]` evita que
    el propio `pgrep` se encuentre a si mismo (su cmdline trae el patron
    literal con corchetes, que la regex ya no casa). Solo el rc decide.
    """
    try:
        r = subprocess.run(["pgrep", "-f", f"resume[ ]{sid}"],
                           capture_output=True)
    except (OSError, subprocess.SubprocessError):
        return False
    return r.returncode == 0


def _jsonl_abierto(path: str | None) -> bool:
    """True si el transcript termina con un turno sin cerrar.

    Un `assistant` sin `tool_use` cierra el turno; un `user` que abre turno o
    un `assistant` con `tool_use` pendiente lo deja abierto. Tipos nuevos del
    CLI (attachment, queue-operation, ...) no deciden: se ignoran.
    """
    if path is None:
        return False
    abierto = False
    try:
        for e in entradas(path):
            tipo = e.get("type")
            if tipo == "user":
                msg = e.get("message") or {}
                contenido = msg.get("content") if isinstance(msg, dict) else None
                if isinstance(contenido, str):
                    abierto = True
            elif tipo == "assistant":
                msg = e.get("message") or {}
                contenido = msg.get("content") if isinstance(msg, dict) else []
                partes = contenido if isinstance(contenido, list) else []
                if any(isinstance(c, dict) and c.get("type") == "tool_use"
                       for c in partes):
                    abierto = True  # herramienta en curso
                else:
                    abierto = False  # texto final: turno cerrado
    except OSError:
        return False
    return abierto


def sesion_ocupada(sid: str, procesos: list[str] | None = None,
                   jsonl: str | None = None) -> bool:
    """Si la sesion tiene un turno activo. OR de dos senales: basta una.

    `procesos` / `jsonl` solo existen para el test determinista; en
    produccion la primera senal sale de `pgrep` y la segunda del transcript.
    """
    if procesos is None:
        if _hay_resume_vivo(sid):
            return True
        procesos = []
    if any(f"resume {sid}" in p or f"resume={sid}" in p for p in procesos):
        return True
    if jsonl is None:
        path = ruta_jsonl(sid)
    elif jsonl == "":
        path = None
    else:
        path = jsonl
    return _jsonl_abierto(path)


def encontrar_sesion(root: str, pm: str) -> str | None:
    """Del buzon a la sesion CLI del unico; solo harness claude, nunca otro."""
    try:
        sid = pm_sessions.sesion(root, inbox.plain(pm), "claude")
    except (OSError, ValueError):
        return None
    if not sid or not ruta_jsonl(sid):
        return None
    return sid


def entregar_aviso(root: str, pm: str, sid: str, texto: str,
                   correr=None) -> bool:
    """Lleva el aviso a una sesion CLI inactiva. Nunca a ocupada ni a app.

    La comprobacion de ocupada se repite aqui dentro (ademas de la espera del
    nucleo): aunque el bucle la viera libre, si se ocupo en el intertanto la
    entrega se prohibe por construccion y no se corre el CLI.
    """
    if es_de_app(sid):
        nucleo.registrar(root, pm, f"skipped: {sid} es sesion de app, cae a hook+check")
        return False
    if sesion_ocupada(sid):
        return False
    if correr is None:
        def correr(cmd):
            return subprocess.run(cmd, stdin=subprocess.DEVNULL,
                                  capture_output=True, text=True)
    # El prompt va ANTES de los flags variadicos: si no, el flag se traga el
    # prompt y el resume falla («No deferred tool marker found», spec humo).
    r = correr([claude(), "-p", texto, "--resume", sid,
                "--output-format", "json"])
    if r.returncode != 0:
        nucleo.registrar(root, pm, f"wake failed for {sid}: "
                         f"{(r.stderr or r.stdout or '').strip()[:200]}")
        return False
    try:
        if json.loads(r.stdout or "{}").get("session_id") != sid:
            nucleo.registrar(root, pm, f"wake failed for {sid}: otro session_id")
            return False
    except ValueError:
        nucleo.registrar(root, pm, f"wake failed for {sid}: salida no JSON")
        return False
    return True


def run(root: str, pm: str, espera: float | None = None,
        intervalo: float | None = None) -> str:
    """Despierta la sesion CLI del buzon mientras lleguen ids nuevos."""
    if espera is None or intervalo is None:
        u = umbrales.leer(root)  # el dueno: hasta 10 min ante ocupada, sin excepcion
        espera = u["claude_espera_s"] if espera is None else espera
        intervalo = u["claude_intervalo_s"] if intervalo is None else intervalo
    with nucleo.candado_buzon(root, pm) as libre:
        if not libre:
            return "another waker is on it"
        return nucleo.bucle_despertar(
            root, pm,
            no_leidos=lambda: [m for m in inbox.messages(root, pm) if m.unread],
            anunciados=lambda sid: nucleo.ids_anunciados(root, pm, sid),
            encontrar_sesion=lambda: encontrar_sesion(root, pm),
            ocupada=sesion_ocupada,
            construir_aviso=lambda ids: nucleo.AVISO.format(
                pm=pm, ids=", ".join(ids),
                script=os.path.abspath(inbox.__file__), root=root),
            entregar=lambda sid, texto: entregar_aviso(root, pm, sid, texto),
            registrar_decision=lambda what: nucleo.registrar(root, pm, what),
            mensaje_sin_sesion=lambda: "skipped: no hay sesion CLI registrada "
                                       "para este buzon",
            espera=espera, intervalo=intervalo,
            dormir=time.sleep, ahora=time.monotonic)


def _puerto(root: str):
    """El puerto claude (harness.py hermano) por ruta."""
    import importlib.util
    ruta = os.path.join(os.path.dirname(os.path.abspath(__file__)), "harness.py")
    spec = importlib.util.spec_from_file_location("puerto_claude_reap", ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["puerto_claude_reap"] = mod
    spec.loader.exec_module(mod)
    return mod.crear(root)


def _puerto_opencode():
    """El modulo puerto opencode: el chequeo pty vive en ese adapter."""
    import importlib.util
    ruta = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                         "..", "opencode", "harness.py"))
    spec = importlib.util.spec_from_file_location("puerto_opencode_pty", ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules["puerto_opencode_pty"] = mod
    spec.loader.exec_module(mod)
    return mod


def main(argv: list[str]) -> int:
    if argv[:1] == ["--reap"]:
        if len(argv) not in (2, 3) or (len(argv) == 3 and argv[2] != "--en-seco"):
            print("uso: wake.py --reap <repo> [--en-seco]", file=sys.stderr)
            return 2
        repo = wake_nucleo.repo_arg(argv[1])
        root = wake_nucleo.mailbox_root(repo)
        en_seco = len(argv) == 3
        h = _puerto(root)
        for line in vigilar.avisar_terminados(h, root, en_seco=en_seco):
            if not en_seco:
                wake_nucleo.log(root, "aviso-dev", line)
            print(line)
        for line in vigilar.reap_borrados(h, root, en_seco=en_seco):
            print(line)
        for line in vigilar.vigilar_turnos(h, root, en_seco=en_seco):
            if not en_seco:
                wake_nucleo.log(root, "vigilante", line)
            print(line)
        for line in vigilar.barrer_forms_colgados(h, root, en_seco=en_seco):
            if not en_seco:
                wake_nucleo.log(root, "form-colgado", line)
            print(line)
        for line in vigilar.avisar_busy_largo(h, root, en_seco=en_seco):
            if not en_seco:
                wake_nucleo.log(root, "busy-largo", line)
            print(line)
        for line in _puerto_opencode().vigilar_pty(repo, en_seco=en_seco):
            if not en_seco:
                wake_nucleo.log(root, "pty", line)
            print(line)
        return 0
    if len(argv) != 2:
        print("uso: wake.py <buzon> <PM>", file=sys.stderr)
        return 2
    print(run(os.path.abspath(argv[0]), argv[1]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
