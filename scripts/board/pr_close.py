#!/usr/bin/env python3
"""CIERRE-POR-PR-MERGEADA: una PR mergeada a main cierra su fila por el título.

Tercera fuente de `closed`, además de los recibos y del trailer `Cierra:`.

Puente fino (RUST-64): el puerto de forja (`instalar`/`con_forja`), el memo
de pasada (`_prs`, `_partes`, `_sha`) y la consulta de `origin/main` se
recogen aquí; la coincidencia del título y la regla `(parte n/n)` viven en
`relay rules` (`trailer.ganadora`, `trailer.declara_parte`,
`trailer.motivo_cierre`). Sin puerto, sin red o con fallo, no cierra nada y
no lanza excepción: queda la regla de siempre.
"""
from __future__ import annotations

import os
import re
import uuid
from contextlib import contextmanager
from contextvars import ContextVar

from core import rust_puente

import board.closes_trailer as cierra_trailer  # noqa: E402  (mismo repo que el trailer, sin red)

LIMITE = 200
SHA_RE = re.compile(r"[0-9a-fA-F]{7,40}\Z")
_FORJA = ContextVar("cierre_pr_forja", default=None)
_SESION = ContextVar("cierre_pr_sesion", default="")
_PUERTO = None


def declara_parte(titulo, ticket) -> str | None:
    """Calificativo de parte declarado en el título, o None. Único parseo."""
    if not isinstance(titulo, str):
        return None
    return rust_puente.llamar("rules", {"op": "trailer.declara_parte",
                                        "titulo": titulo,
                                        "ticket": ticket})["parte"]


def instalar(consultar):
    """El adapter instala su consulta una vez; el núcleo nunca la nombra."""
    global _PUERTO
    _PUERTO = consultar


@contextmanager
def con_forja(consultar):
    """Ámbito con un puerto propio: doble de los tests o consulta de la pasada."""
    token = _FORJA.set(consultar)
    sesion = _SESION.set(uuid.uuid4().hex[:8])  # caché propia por ámbito
    try:
        yield
    finally:
        _FORJA.reset(token)
        _SESION.reset(sesion)


def _prs(gr, repo, consultar, ambito=None, lector=None):
    """Lista de PRs mergeadas: memo del refresco, o del ámbito, o el puerto."""
    real = os.path.realpath(repo)
    memo = lector if lector is not None else ambito
    if memo is not None:
        cierre = memo.__dict__.setdefault("cierres_pr", {})
        if real in cierre:
            return cierre[real]
    try:
        prs = consultar(real, LIMITE)
        if not isinstance(prs, list):
            prs = []
    except Exception:
        prs = []
    if memo is not None:
        cierre[real] = prs
    return prs


def _sha(pr):
    valor = pr.get("mergeCommit")
    sha = valor.get("oid") if isinstance(valor, dict) else valor
    return sha if isinstance(sha, str) and SHA_RE.fullmatch(sha) else None


def _partes(gr, ticket, ambito, lector=None):
    """Partes declaradas del ticket: una lectura por ticket, memo del refresco."""
    # RUST-70-STATUS: the board is native; `relay status partes` reads `## Partes`.
    from core import rust_puente
    memo = lector if lector is not None else ambito
    if memo is None:
        try:
            filas = rust_puente.llamar("status", {"op": "partes", "gestion": gr, "ticket": ticket})["partes"]
        except Exception:
            return []
        return [(f.get("parte", ""), f.get("deps", [])) for f in filas]
    memo = memo.__dict__.setdefault("cierres_partes", {})
    clave = (os.path.realpath(gr), ticket)
    if clave not in memo:
        memo[clave] = _partes(gr, ticket, None)
    return memo[clave]


def _en_main(sha, repo) -> bool:
    """Whether `sha` is an ancestor of `origin/main` (RUST-70-STATUS, native board)."""
    import re
    import subprocess
    if not isinstance(sha, str) or not re.fullmatch(r"[0-9a-fA-F]+", sha or ""):
        return False
    try:
        r = subprocess.run(["git", "-C", repo, "merge-base", "--is-ancestor", sha, "origin/main"],
                           capture_output=True, timeout=30)
    except (OSError, subprocess.SubprocessError):
        return False
    return r.returncode == 0


def ganador(ticket, gr, ambito=None, consultar=None, lector=None):
    """PR mergeada que cierra `ticket`, o None. Sin forja: None, sin error."""
    # RUST-70-STATUS: the board is native; ancestry reads git directly.
    puesto = consultar or _FORJA.get() or _PUERTO
    if puesto is None:
        return None
    repo = cierra_trailer.repo_de(gr)
    if not repo:
        return None
    declaradas = len(_partes(gr, ticket, ambito, lector))
    candidatas, prs = [], []
    for pr in _prs(gr, repo, puesto, ambito, lector):
        if not isinstance(pr, dict):
            continue
        titulo = pr.get("title")
        if not isinstance(titulo, str):
            continue
        sha = _sha(pr)
        candidatas.append({"titulo": titulo, "sha": sha,
                           "en_main": bool(sha) and _en_main(sha, repo)})
        prs.append(pr)
    indice = rust_puente.llamar("rules", {"op": "trailer.ganadora", "ticket": ticket,
                                          "declaradas": declaradas,
                                          "candidatas": candidatas})["indice"]
    return prs[indice] if indice is not None else None


def cerrado(ticket, gr, ambito=None, consultar=None, lector=None) -> bool:
    return ganador(ticket, gr, ambito, consultar, lector) is not None


def razon(ticket, gr, ambito=None, consultar=None, lector=None) -> str | None:
    pr = ganador(ticket, gr, ambito, consultar, lector)
    if pr is None:
        return None
    numero = pr.get("number")
    return rust_puente.llamar("rules", {"op": "trailer.motivo_cierre",
                                        "numero": numero if isinstance(numero, int)
                                        and not isinstance(numero, bool) else None})["motivo"]
