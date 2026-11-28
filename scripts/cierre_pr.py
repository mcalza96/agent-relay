#!/usr/bin/env python3
"""CIERRE-POR-PR-MERGEADA: una PR mergeada a main cierra su fila por el título.

Tercera fuente de `closed`, además de los recibos y del trailer `Cierra:`.
Este módulo no conoce la forja: recibe una lista de PRs ya consultada por un
puerto inyectado (`con_forja` para un ámbito, `instalar` para el adapter).
Sin puerto, sin red o con fallo, no cierra nada y no lanza excepción: queda la
regla de siempre. Una lectura por repo y por ticket y pasada, con TTL corto en `.sesiones/`.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import time
import uuid
from contextlib import contextmanager
from contextvars import ContextVar

import cierra_trailer  # noqa: E402  (mismo repo que el trailer, sin red)

LIMITE = 200
TTL_SEG = 60
PARTE_RE = re.compile(r"\(\s*parte\s+(\d+)\s*/\s*(\d+)\s*\)", re.IGNORECASE)
SHA_RE = re.compile(r"[0-9a-fA-F]{7,40}\Z")
_FORJA = ContextVar("cierre_pr_forja", default=None)
_SESION = ContextVar("cierre_pr_sesion", default="")
_PUERTO = None


def _id_re(ticket):
    """Coincidencia exacta del ID, compartida por cierre y registro."""
    return re.compile(re.escape(ticket) + r"(?=:|\s)")


def declara_parte(titulo, ticket) -> str | None:
    """Calificativo de parte declarado en el título, o None. Único parseo."""
    if not isinstance(titulo, str):
        return None
    id_encontrado = _id_re(ticket).match(titulo)
    if id_encontrado is not None:
        calificativo = re.match(r"\s*\(([^()]*)\)", titulo[id_encontrado.end():])
        if calificativo is not None and calificativo.group(1).strip():
            return calificativo.group(1).strip()
    marca = PARTE_RE.search(titulo)
    if marca is not None:
        return f"parte {marca.group(1)}/{marca.group(2)}"
    return None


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


def _clave(repo, consultar):
    semilla = (f"{os.path.realpath(repo)}\0{_SESION.get()}\0"
               f"{getattr(consultar, '__module__', '')}."
               f"{getattr(consultar, '__qualname__', '')}:{id(consultar)}")
    return hashlib.sha256(semilla.encode()).hexdigest()[:12]


def _prs(gr, repo, consultar, ambito=None):
    """Lista de PRs mergeadas: memo de la pasada, TTL en disco, o el puerto."""
    real = os.path.realpath(repo)
    if ambito is not None:
        memo = ambito.__dict__.setdefault("cierres_pr", {})
        if real in memo:
            return memo[real]
    ruta = os.path.join(gr, ".sesiones", f"cierre-pr-{_clave(repo, consultar)}.json")
    try:
        with open(ruta, encoding="utf-8") as f:
            datos = json.load(f)
        if (isinstance(datos, dict) and isinstance(datos.get("prs"), list)
                and time.time() - float(datos.get("ts", 0)) < TTL_SEG):
            prs = datos["prs"]
        else:
            prs = None
    except (OSError, ValueError, TypeError):
        prs = None
    if prs is None:
        try:
            prs = consultar(real, LIMITE)
            if not isinstance(prs, list):
                prs = []
            os.makedirs(os.path.dirname(ruta), exist_ok=True)
            tmp = f"{ruta}.{os.getpid()}"
            with open(tmp, "w", encoding="utf-8") as f:
                json.dump({"ts": time.time(), "prs": prs}, f)
            os.replace(tmp, ruta)
        except Exception:
            prs = []
    if ambito is not None:
        memo[real] = prs
    return prs


def _sha(pr):
    valor = pr.get("mergeCommit")
    sha = valor.get("oid") if isinstance(valor, dict) else valor
    return sha if isinstance(sha, str) and SHA_RE.fullmatch(sha) else None


def _partes(gr, ticket, ambito):
    """Partes declaradas del ticket: una lectura por ticket, memo de la pasada."""
    import status  # perezoso: reusa el lector único de `## Partes`
    if ambito is None:
        return status.partes(gr, ticket)
    memo = ambito.__dict__.setdefault("cierres_partes", {})
    clave = (os.path.realpath(gr), ticket)
    if clave not in memo:
        memo[clave] = status.partes(gr, ticket)
    return memo[clave]


def _cierra_titulo(titulo, declaradas):
    """Con n ≥ 2 declaradas cierra solo `(parte n/n)`; si no, rige la regla de hoy."""
    m = PARTE_RE.search(titulo)
    if declaradas >= 2:
        return bool(m) and int(m.group(1)) == declaradas and int(m.group(2)) == declaradas
    return not m or int(m.group(1)) >= int(m.group(2))


def ganador(ticket, gr, ambito=None, consultar=None):
    """PR mergeada que cierra `ticket`, o None. Sin forja: None, sin error."""
    puesto = consultar or _FORJA.get() or _PUERTO
    if puesto is None:
        return None
    repo = cierra_trailer.repo_de(gr)
    if not repo:
        return None
    declaradas = len(_partes(gr, ticket, ambito))
    # Coincidencia exacta del ID: `MOTOR-XY` no cierra `MOTOR-X`.
    id_re = _id_re(ticket)
    for pr in _prs(gr, repo, puesto, ambito):
        if not isinstance(pr, dict):
            continue
        titulo, sha = pr.get("title"), _sha(pr)
        if (not isinstance(titulo, str) or not id_re.match(titulo)
                or not _cierra_titulo(titulo, declaradas) or not sha):
            continue
        import status  # perezoso: reusa el conjunto de `origin/main` de la pasada
        if status._sha_en_main(sha, repo):
            return pr
    return None


def cerrado(ticket, gr, ambito=None, consultar=None) -> bool:
    return ganador(ticket, gr, ambito, consultar) is not None


def razon(ticket, gr, ambito=None, consultar=None) -> str | None:
    pr = ganador(ticket, gr, ambito, consultar)
    if pr is None:
        return None
    numero = pr.get("number")
    if isinstance(numero, int) and not isinstance(numero, bool):
        return f"PR mergeada #{numero}"
    return "PR mergeada"
