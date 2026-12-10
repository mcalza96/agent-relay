#!/usr/bin/env python3
"""El barrido avisa al PO los PR abiertos/listos, una vez por repositorio, PR y SHA."""
from __future__ import annotations

from core import main as refmain
import datetime
import glob
from core.paths import queue_dir
import json
import os
import re
import subprocess
from urllib.parse import urlsplit

from worktree.state import FINAL, Espera, fallo, recibos as leer_recibos

REPOSITORY = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]*/[A-Za-z0-9][A-Za-z0-9_.-]*")
SHA = re.compile(r"[0-9a-f]{40}")


def _nombre_de_github(repo: str) -> str | None:
    """owner/name del remoto de GitHub, o None si no lo es (vía anterior)."""
    origin = subprocess.run(['git', '-C', repo, 'config', '--get', 'remote.origin.url'],
                            capture_output=True, text=True)
    if origin.returncode:
        return None
    url = origin.stdout.strip()
    if '://' in url:
        host = urlsplit(url).netloc.rsplit('@', 1)[-1].split(':', 1)[0]
    else:
        m = re.match(r'(?:[^@:/]+@)?([^:/]+):', url)
        host = m.group(1) if m else ''
    if host.lower() not in ('github.com', 'www.github.com'):
        return None
    try:
        return _origin_name(url)
    except ValueError:
        return None


def _gh(repo: str, *args: str) -> str:
    # El nombre ya está en el remoto: un solo punto evita el `gh repo view`
    # (GraphQL) de pull_identity, _pulls y despliegue._repo a la vez.
    if args[:2] == ('repo', 'view'):
        nombre = _nombre_de_github(repo)
        if nombre:
            return nombre + '\n'
    result = subprocess.run(['gh', *args], cwd=repo, capture_output=True, text=True)
    if result.returncode:
        stderr = result.stderr.strip()
        if 'rate limit' in stderr.lower():
            lineas = [linea for linea in stderr.splitlines() if linea.strip()]
            raise Espera(f"gh {' '.join(args)}: {stderr}", tipo='transitorio',
                         de=lineas[0] if lineas else '')
        raise fallo(f"gh {' '.join(args)}", stderr)
    return result.stdout


def gh(repo: str, *args: str) -> str:
    """Envoltorio público de `_gh` para los comandos de GitHub del núcleo."""
    return _gh(repo, *args)


def merged_prs(repo: str, limite: int = 200) -> list[dict]:
    """Puerto de forja: PRs mergeadas a main, para el cierre por título.

    Es la única función que nombra `gh`; el núcleo recibe la lista inyectada.
    Un fallo (sin `gh`, sin red, respuesta ilegible) se deja llegar al núcleo,
    que lo convierte en «no hay cierre nuevo» sin romper la pasada.
    """
    crudo = _gh(repo, 'pr', 'list', '--state', 'merged', '--base', refmain.NOMBRE,
                '--json', 'number,title,mergeCommit', '--limit', str(limite))
    datos = json.loads(crudo)
    if not isinstance(datos, list) or any(not isinstance(p, dict) for p in datos):
        raise ValueError('lista de PRs mergeadas inválida')
    return datos


# PY-CUT-LAUNCHER-BOARD: el puerto de forja queda aquí para el cierre nativo
# (FUENTE-UNICA-S6); `board/pr_close.py` murió sin llamadores vivos y el
# tablero nativo fija `pr_closed=false` sin puerto (ver `status.rs`).
def _origin_name(url: str) -> str:
    if '://' in url:
        path = urlsplit(url).path
    else:
        match = re.fullmatch(r'(?:[^@:/]+@)?[^:/]+:(.+)', url)
        path = match.group(1) if match else ''
    name = path.strip('/').removesuffix('.git')
    if not REPOSITORY.fullmatch(name):
        raise ValueError('origin no identifica un repositorio owner/name')
    return name


def pull_identity(repo: str, number: int, *, require_open: bool = False) -> dict:
    """Identidad observada del PR contra main en el repositorio de origin."""
    if not isinstance(number, int) or isinstance(number, bool) or number < 1:
        raise ValueError('PR inválido')
    origin = subprocess.run(['git', '-C', repo, 'config', '--get', 'remote.origin.url'],
                            capture_output=True, text=True)
    if origin.returncode:
        raise ValueError('no se pudo verificar origin')
    expected = _origin_name(origin.stdout.strip())
    name = _gh(repo, 'repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner').strip()
    if not REPOSITORY.fullmatch(name) or name.lower() != expected.lower():
        raise ValueError('GitHub devolvió un repositorio distinto de origin')
    pr = json.loads(_gh(repo, 'api', f'repos/{name}/pulls/{number}'))
    if not isinstance(pr, dict):
        raise ValueError('respuesta de PR inválida')
    if require_open and (pr.get('state') != 'open' or pr.get('merged') is True):
        raise ValueError('el PR ya no está abierto para revisión')
    base, head = pr.get('base') or {}, pr.get('head') or {}
    if any(not isinstance(value, dict) for value in (base, head)):
        raise ValueError('PR sin base/head verificable')
    if any(not isinstance(value.get('repo'), dict) for value in (base, head)):
        raise ValueError('PR sin repositorio verificable')
    url = urlsplit(pr.get('html_url') or '')
    if (pr.get('number') != number or not isinstance(pr.get('number'), int)
            or isinstance(pr.get('number'), bool)
            or base.get('ref') != refmain.NOMBRE or (base.get('repo') or {}).get('full_name') != name
            or (head.get('repo') or {}).get('full_name') != name
            or not isinstance(head.get('ref'), str) or not head['ref']
            or not isinstance(head.get('sha'), str) or not SHA.fullmatch(head['sha'])
            or url.scheme != 'https' or not url.netloc
            or url.path.rstrip('/') != f'/{name}/pull/{number}'):
        raise ValueError('PR no corresponde al número/repositorio/main o carece de head verificable')
    titulo = pr.get('title')
    if not isinstance(titulo, str) or not titulo.strip():
        raise ValueError('PR sin título verificable')
    return dict(pr=number, pr_repo=name, pr_branch=head['ref'], pr_head=head['sha'],
                pr_title=titulo)
