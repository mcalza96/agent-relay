#!/usr/bin/env python3
"""Driver Claude Code del despertar: lectura del transcript y entrega.

Biblioteca interna de `harness.py` (FRONTERA-CERO-PUERTO, P4-A): todo privado,
sin CLI propio. El bucle, la politica y el registro viven en el nucleo; el
`registrar` se inyecta desde el puerto, nunca se importa.
"""
from __future__ import annotations

import glob
import json
import os
import shutil
import subprocess

# Turnos nacidos por CLI (`claude -p ... < /dev/null`, 2.1.301): valores
# observados en el `.jsonl` de la sesion desechable b51337f7 (humo EJEC-0D).
# Ante cualquier valor desconocido el driver se niega (solo CLI despierta).
_CLI_ENTRYPOINTS = {"sdk-cli"}
_CLI_TURN_ORIGINS = {"sdk"}
_CLI_PROMPT_SOURCES = {"sdk"}


def _claude() -> str:
    return shutil.which("claude") or os.path.expanduser("~/.local/bin/claude")


def _dir_proyectos() -> str:
    return os.environ.get("CLAUDE_PROJECTS_DIR",
                          os.path.expanduser("~/.claude/projects"))


def _ruta_jsonl(sid: str, base: str | None = None) -> str | None:
    """El transcript `<sid>.jsonl` del CLI, o None si no existe."""
    hits = glob.glob(os.path.join(base or _dir_proyectos(), "*", sid + ".jsonl"))
    return hits[0] if hits else None


def _entradas(path: str):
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


def _ultimo_usuario(path: str) -> dict | None:
    """La ultima entrada `user` que abre un turno (no tool_result ni avisos)."""
    ultimo = None
    for e in _entradas(path):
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


def _es_de_app(sid: str, path: str | None = None) -> bool:
    """True si la sesion no es CLI (o no se sabe): no se despierta."""
    path = path if path is not None else _ruta_jsonl(sid)
    if path is None:
        return True  # sin transcript no hay prueba de CLI: no se toca
    try:
        ultimo = _ultimo_usuario(path)
    except OSError:
        return True
    if not ultimo:
        return True
    return (ultimo.get("entrypoint") not in _CLI_ENTRYPOINTS
            or ultimo.get("turnOrigin") not in _CLI_TURN_ORIGINS
            or ultimo.get("promptSource") not in _CLI_PROMPT_SOURCES)


def _hay_resume_vivo(sid: str) -> bool:
    """True si un `claude --resume <sid>` corre ahora en esta maquina."""
    try:
        r = subprocess.run(["pgrep", "-f", f"resume[ ]{sid}"],
                           capture_output=True)
    except (OSError, subprocess.SubprocessError):
        return False
    return r.returncode == 0


def _jsonl_abierto(path: str | None) -> bool:
    """True si el transcript termina con un turno sin cerrar."""
    if path is None:
        return False
    abierto = False
    try:
        for e in _entradas(path):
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


def _sesion_ocupada(sid: str, procesos: list[str] | None = None,
                    jsonl: str | None = None) -> bool:
    """Si la sesion tiene un turno activo. OR de dos senales: basta una."""
    if procesos is None:
        if _hay_resume_vivo(sid):
            return True
        procesos = []
    if any(f"resume {sid}" in p or f"resume={sid}" in p for p in procesos):
        return True
    if jsonl is None:
        path = _ruta_jsonl(sid)
    elif jsonl == "":
        path = None
    else:
        path = jsonl
    return _jsonl_abierto(path)


def _entregar_aviso(root: str, pm: str, sid: str, texto: str,
                    correr=None, registrar=None) -> bool:
    """Lleva el aviso a una sesion CLI inactiva. Nunca a ocupada ni a app.

    El registro lo inyecta el puerto; este modulo solo decide y devuelve.
    """
    registrar = registrar or (lambda *_a: None)
    if _es_de_app(sid):
        registrar(root, pm, f"skipped: {sid} es sesion de app, cae a hook+check")
        return False
    if _sesion_ocupada(sid):
        return False
    if correr is None:
        def correr(cmd):
            return subprocess.run(cmd, stdin=subprocess.DEVNULL,
                                  capture_output=True, text=True)
    # El prompt va ANTES de los flags variadicos: si no, el flag se traga el
    # prompt y el resume falla.
    r = correr([_claude(), "-p", texto, "--resume", sid,
                "--output-format", "json"])
    if r.returncode != 0:
        registrar(root, pm, f"wake failed for {sid}: "
                  f"{(r.stderr or r.stdout or '').strip()[:200]}")
        return False
    try:
        if json.loads(r.stdout or "{}").get("session_id") != sid:
            registrar(root, pm, f"wake failed for {sid}: otro session_id")
            return False
    except ValueError:
        registrar(root, pm, f"wake failed for {sid}: salida no JSON")
        return False
    return True
