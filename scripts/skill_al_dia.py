#!/usr/bin/env python3
"""Capas 2-3 de SKILL-AL-DIA (ticket SKILL-AL-DIA-2): verificar al ejecutar y avisar del texto.

Capa 2: `relay` (punto de entrada único, scripts/relay.py) compara la skill
instalada con `refs/remotes/origin/main` usando el último fetch, SIN red en
cada llamada. Si está atrasada y el avance es fast-forward limpio, se
actualiza sola (merge local del ref ya traído, sin fetch) y la acción sigue.
Si no se puede (cambios locales, otra rama, divergencia), rechaza con mensaje
claro y avisa al PO por buzón. En modo binario (corre desde relay.pyz) no hay
checkout que comparar: la vía es `relay update` contra la última release.

Capa 3: cuando la versión cambia, deja en el buzón de cada sesión gestionada
activa «skill actualizada a <sha>: relee SKILL.md y <refs>», con la lista de
.md cambiados entre las dos versiones.

Todo git aquí es local (rev-parse, rev-list, status, merge de un ref ya
traído, diff entre shas): ningún comando toca la red. Best-effort como la
capa 1: si la skill no se puede comparar (no es clon, sin fetch previo) o no
se resuelve el buzón, la acción sigue sin ruido.

Módulo librería (sin main): no queda expuesto como subcomando de relay.
"""
from __future__ import annotations

import os
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

REMOTO = "refs/remotes/origin/main"
RAMA_ESPERADA = "main"
REMITENTE = "relay"
DESTINO_BLOQUEO = "PO"

_MENSAJE_ATRASADA = "[bloqueo] skill atrasada en %d commits y no se puede avanzar: %s"


class NoVerificable(Exception):
    """La skill no se puede comparar: no es clon, sin fetch previo o error ajeno."""


def _corre(skill: str, *args: str) -> str:
    """Corre un git local en la skill; ValueError si falla (sin red en ningún caso)."""
    resultado = subprocess.run(["git", "-C", skill, *args], capture_output=True,
                               text=True, timeout=120)
    if resultado.returncode:
        detalle = (resultado.stderr or resultado.stdout).strip()
        raise ValueError("git %s: %s" % (" ".join(args), detalle))
    return resultado.stdout.strip()


def _es_binario() -> bool:
    """True si este relay corre desde relay.pyz (DIST: sin checkout que comparar)."""
    import relay
    return relay._pyz() is not None


def _skill_dir() -> str:
    import install
    return str(install.skill_dir())


def _raiz_buzon() -> str | None:
    """Carpeta inbox del proyecto en curso (cwd), o None si no se resuelve."""
    try:
        import gestion
        buzon = gestion.inbox_root(os.getcwd())
    except Exception:
        return None
    return buzon if os.path.isdir(buzon) else None


def _buzones(raiz: str) -> list:
    import inbox
    return inbox.mailboxes(raiz)


def _enviar(raiz: str, to: str, texto: str) -> None:
    import inbox
    inbox.send(raiz, to, REMITENTE, texto)


def estado(git, skill: str) -> dict:
    """Foto local de la skill. Lanza NoVerificable si no se puede comparar."""
    try:
        git(skill, "rev-parse", "--git-dir")
    except Exception:
        raise NoVerificable("no es un clon git: %s" % skill)
    try:
        remoto = git(skill, "rev-parse", REMOTO)
    except Exception:
        raise NoVerificable("sin fetch previo de origin/main")
    head = git(skill, "rev-parse", "HEAD")
    rama = git(skill, "rev-parse", "--abbrev-ref", "HEAD")
    limpio = not git(skill, "status", "--porcelain")
    atras = int(git(skill, "rev-list", "--count", head + ".." + remoto))
    adelante = int(git(skill, "rev-list", "--count", remoto + ".." + head))
    return {"head": head, "remoto": remoto, "rama": rama, "limpio": limpio,
            "atras": atras, "adelante": adelante}


def avanzar(git, skill: str, remoto: str) -> str:
    """Avanza la skill al ref ya traído, sin fetch. Devuelve el nuevo head."""
    git(skill, "merge", "--ff-only", remoto)
    return git(skill, "rev-parse", "HEAD")


def md_cambiados(git, skill: str, viejo: str, nuevo: str) -> list:
    """Archivos .md que cambian entre dos versiones, ordenados. Vacío si no se sabe."""
    try:
        salida = git(skill, "diff", "--name-only", viejo, nuevo)
    except Exception:
        return []
    return sorted({linea.strip() for linea in salida.splitlines()
                   if linea.strip().endswith(".md")})


def texto_actualizada(sha: str, mds: list) -> str:
    """Aviso de capa 3 con el sha y la lista de .md cambiados."""
    resto = [m for m in mds if m != "SKILL.md"]
    if resto:
        return "[aviso] skill actualizada a %s: relee SKILL.md y %s" % (sha, ", ".join(resto))
    if "SKILL.md" in mds:
        return "[aviso] skill actualizada a %s: relee SKILL.md" % sha
    return "[aviso] skill actualizada a %s: relee SKILL.md (sin cambios en .md)" % sha


def _avisar_bloqueo(enviar, raiz_buzon: str | None, mensaje: str) -> None:
    if raiz_buzon is None:
        try:
            raiz_buzon = _raiz_buzon()
        except Exception:
            return
    if raiz_buzon is None:
        return
    if enviar is None:
        enviar = _enviar
    try:
        enviar(raiz_buzon, DESTINO_BLOQUEO, mensaje)
    except Exception:
        pass


def _avisar_actualizada(enviar, buzones, raiz_buzon: str | None,
                        git, skill: str, viejo: str, nuevo: str) -> None:
    if raiz_buzon is None:
        try:
            raiz_buzon = _raiz_buzon()
        except Exception:
            return
    if raiz_buzon is None:
        return
    if enviar is None:
        enviar = _enviar
    if buzones is None:
        buzones = _buzones
    try:
        destinos = buzones(raiz_buzon)
    except Exception:
        return
    if not destinos:
        return
    texto = texto_actualizada(nuevo, md_cambiados(git, skill, viejo, nuevo))
    for to in destinos:
        try:
            enviar(raiz_buzon, to, texto)
        except Exception:
            pass


def verificar(git=None, skill: str | None = None, enviar=None, buzones=None,
              raiz_buzon: str | None = None, en_binario: bool | None = None) -> str | None:
    """Puerta de capa 2 (+ capa 3 al actualizar). None = la acción puede correr.

    Compara la skill instalada con refs/remotes/origin/main sin red. Si está
    atrasada y el avance es fast-forward limpio, se actualiza sola, avisa a
    cada sesión gestionada activa (capa 3) y devuelve None. Si no se puede
    avanzar, devuelve el mensaje de rechazo («skill atrasada en N commits y no
    se puede avanzar: <causa>») y avisa al PO. Todo best-effort: lo que no se
    puede comparar o avisar no bloquea la acción.

    Los parámetros son el punto de sutura para los tests (dobles, sin
    procesos reales): `git(skill, *args) -> salida`, `enviar(raiz, to, texto)`,
    `buzones(raiz) -> [nombres]`.
    """
    _git = git if git is not None else _corre
    if en_binario is None:
        try:
            en_binario = _es_binario()
        except Exception:
            en_binario = False
    if en_binario:
        return None
    if skill is None:
        try:
            skill = _skill_dir()
        except Exception:
            return None
    try:
        foto = estado(_git, skill)
    except Exception:
        return None
    if foto["atras"] <= 0:
        return None
    n = foto["atras"]
    if foto["rama"] != RAMA_ESPERADA:
        rama = foto["rama"] if foto["rama"] != "HEAD" else "detached HEAD"
        causa = "otra rama %s" % rama
    elif not foto["limpio"]:
        causa = "cambios locales"
    elif foto["adelante"] > 0:
        causa = "divergencia"
    else:
        causa = None
    if causa is not None:
        mensaje = _MENSAJE_ATRASADA % (n, causa)
        _avisar_bloqueo(enviar, raiz_buzon, mensaje)
        return mensaje
    try:
        nuevo = avanzar(_git, skill, foto["remoto"])
    except Exception as exc:
        detalle = str(exc).strip().splitlines()[0] if str(exc).strip() else "falló"
        mensaje = _MENSAJE_ATRASADA % (n, "no se pudo avanzar: %s" % detalle)
        _avisar_bloqueo(enviar, raiz_buzon, mensaje)
        return mensaje
    _avisar_actualizada(enviar, buzones, raiz_buzon, _git, skill,
                        foto["head"], nuevo)
    return None
