#!/usr/bin/env python3
"""Un recordatorio cuyo hecho ya se resolvió no se envía (AVISO-OBSOLETO-SE-CIERRA).

`hecho_resuelto(referencia)` es la única consulta: toma la referencia que el
mensaje ya trae (`[pr:owner/repo#N@sha]`, `repo#N`, sha o ticket) y devuelve la
evidencia de que el hecho se resolvió, o None. Si no hay referencia o la
consulta falla (sin red, sin cliente, sin repo), devuelve None: fail-open hacia
avisar, nunca hacia callar algo vigente.

Consultar no envía. `revisar` es el único punto que, además de consultar,
marca el mensaje original como leído con la nota `resuelto: <evidencia>`, sin
abrir un mensaje nuevo. Todo recordatorio, escalamiento o re-aviso pasa por él
antes de escribir en un buzón.
"""
from __future__ import annotations

from core import main as refmain
from core import rust_puente

import datetime
import glob
import json
import os
import re
import subprocess
import time

# PR explícita, con sha opcional; PR corta `repo#N`; sha etiquetado; ticket STATUS.
_PR_RE = re.compile(r"\[pr:(?P<repo>[^\]#]+)#(?P<num>\d+)(?:@(?P<sha>[0-9a-fA-F]{7,40}))?\]")
_PR_CORTA_RE = re.compile(r"\b(?P<repo>[A-Za-z0-9_.-]+)#(?P<num>\d+)\b")
# R2: un hexadecimal suelto en el texto no es referencia. Solo vale el sha de
# `[pr:…@sha]` (arriba) o uno etiquetado `sha|head|commit <sha>`.
_SHA_ETIQUETA_RE = re.compile(r"\b(?:sha|head|commit)\s+(?P<sha>[0-9a-fA-F]{7,40})\b", re.IGNORECASE)
# Valida una referencia ya extraída: el sha suelto entero, sin texto alrededor.
_SHA_RE = re.compile(r"^(?P<sha>[0-9a-fA-F]{7,40})$")
_TICKET_RE = re.compile(r"\b(?P<ticket>[A-Z][A-Z0-9]{1,}-\d+)\b")
# `M-NNN` es un id de mensaje, no un ticket: dos letras como mínimo lo excluyen.
_ESTADOS_RESUELTOS = ("merged", "closed")
_TICKET_RESUELTOS = ("closed", "dropped")


def referencia_de(texto: str | None) -> str | None:
    """La primera referencia consultable del texto, o None (fail-open)."""
    if not texto:
        return None
    for patron in (_PR_RE, _PR_CORTA_RE, _SHA_ETIQUETA_RE, _TICKET_RE):
        m = patron.search(texto)
        if m:
            return m.group("sha") if patron is _SHA_ETIQUETA_RE else m.group(0)
    return None


def _pr_estado(repo: str, num: int) -> str:
    """Estado de la PR en su repo (`MERGED`/`CLOSED`/`OPEN`); levanta si falla."""
    r = subprocess.run(
        ["gh", "pr", "view", str(num), "--repo", repo, "--json", "state"],
        capture_output=True, text=True, check=False, timeout=20)
    if r.returncode != 0:
        raise RuntimeError(f"sin estado de {repo}#{num}: {r.stderr.strip()}")
    return str(json.loads(r.stdout).get("state", "")).lower()


def _repo_path(repo: str | None, root: str | None) -> str:
    """Directorio local del repo de la referencia; None/inexistente => root."""
    base = os.path.abspath(root) if root else os.getcwd()
    if not repo:
        return base
    nombre = repo.rsplit("/", 1)[-1]
    candidato = os.path.join(os.path.dirname(base), nombre)
    if os.path.isdir(os.path.join(candidato, ".git")):
        return candidato
    return base


def _es_ancestro(repo: str | None, sha: str, root: str | None) -> bool:
    """¿El sha es ancestro de origin/main en el repo de la referencia?"""
    r = subprocess.run(
        ["git", "-C", _repo_path(repo, root), "merge-base", "--is-ancestor",
         sha, refmain.REMOTO], capture_output=True, check=False, timeout=20)
    return r.returncode == 0


def _estado_ticket(ticket: str, root: str | None) -> str:
    """Estado del ticket en STATUS; levanta si no aparece (fail-open)."""
    base = os.path.dirname(os.path.abspath(root)) if root else os.getcwd()
    for path in glob.glob(os.path.join(base, "*", "STATUS.md")):
        try:
            with open(path, encoding="utf-8") as f:
                lineas = f.read().splitlines()
        except OSError:
            continue
        for linea in lineas:
            if not re.search(r"\b" + re.escape(ticket) + r"\b", linea):
                continue
            celdas = [c.strip() for c in linea.split("|")]
            if len(celdas) > 3 and celdas[3]:
                return celdas[3].split()[0].lower()
    raise RuntimeError(f"ticket {ticket} no encontrado en STATUS")


def _por_pr(repo: str, num: int, sha: str | None, root: str | None,
            memo: dict, red: bool) -> str | None:
    clave = (repo, num)
    if clave not in memo:
        # R2: la proyección no consulta la red; en `check`, una sola consulta
        # por PR por pasada. El memo se comparte entre revisar/escala/alarma.
        if red:
            memo[clave] = str(_pr_estado(repo, num)).lower()
        else:
            from messaging import to_owner  # diferido: to_owner importa este módulo
            memo[clave] = "merged" if num in to_owner.prs_mergeadas(root) else "open"
    estado = memo[clave]
    if estado in _ESTADOS_RESUELTOS:
        return f"PR {repo}#{num} {estado}"
    # PR abierta: el sha que trae puede estar ya en main.
    return _por_sha(sha or "", repo, root)


def _por_sha(sha: str, repo: str | None, root: str | None) -> str | None:
    if not sha:
        return None
    if _es_ancestro(repo, sha, root):
        return f"sha {sha} en origin/main de {repo or _repo_path(None, root)}"
    return None


def _por_ticket(ticket: str, root: str | None) -> str | None:
    estado = str(_estado_ticket(ticket, root)).lower()
    if estado in _TICKET_RESUELTOS:
        return f"ticket {ticket} {estado}"
    return None


def hecho_resuelto(referencia: str | None, *, root: str | None = None,
                   memo: dict | None = None, red: bool = True) -> str | None:
    """Evidencia de que el hecho ya se resolvió, o None si sigue vigente o
    si la consulta falló. Nunca lanza: el aviso se envía como hoy ante duda.

    `memo` comparte el estado de PR dentro de una pasada (una consulta por PR);
    `red=False` sustituye `gh` por los recibos locales, para la proyección.
    """
    if not referencia or not referencia.strip():
        return None
    memo = memo if isinstance(memo, dict) else {}
    try:
        if m := _PR_RE.search(referencia):
            return _por_pr(m.group("repo"), int(m.group("num")),
                           m.group("sha"), root, memo, red)
        if m := _PR_CORTA_RE.search(referencia):
            return _por_pr(m.group("repo"), int(m.group("num")), None,
                           root, memo, red)
        if m := _SHA_RE.search(referencia):
            return _por_sha(m.group("sha"), None, root)
        if m := _TICKET_RE.search(referencia):
            return _por_ticket(m.group("ticket"), root)
    except Exception:
        return None  # fail-open: sin red, sin cliente, sin repo, sin STATUS
    return None


def _llamar(carga: dict) -> dict:
    """Pure resolved-reference decisions live in `relay notice` (RUST-31)."""
    return rust_puente.llamar("notice", carga)


def _referencia_estructurada(referencia: str | None) -> dict | None:
    """Structured reference for the bridge; None when the text cites nothing."""
    return _llamar({"op": "resuelto.referencia", "texto": referencia}).get("referencia")


def hecho_en_curso(referencia, desde, *, root) -> str | None:
    """Evidencia de que el hecho está en curso, o None (se avisa).

    RUST-31: reemplaza a `messaging.in_progress` (borrado). La clave y la
    evidencia las decide `relay notice`; el barrido (encargos posteriores,
    índice, devoluciones con PM vivo) sigue aquí, junto a la red.
    """
    from messaging import store  # diferido: store se importa desde este paquete
    if not referencia or desde is None:
        return None
    try:
        inicio = datetime.datetime.strptime(str(desde).strip(), store.FMT).timestamp()
    except (AttributeError, ValueError):
        return None
    ref = _referencia_estructurada(referencia if isinstance(referencia, str) else None)
    if not ref:
        return None
    clave = _llamar({"op": "resuelto.clave_curso", "referencia": ref}).get("clave")
    if not clave:
        return None
    objeto = f"{clave['repo']}#{clave['num']}"
    sha = clave.get("sha")
    try:
        posteriores = []
        for buzon in store.mailboxes(root):
            for mensaje in store.messages(root, buzon):
                if not re.match(r"^\[encargo\](?:\s|$)", mensaje.text or "", re.IGNORECASE):
                    continue
                if mensaje.sender in store.SISTEMA:
                    continue
                try:
                    when = datetime.datetime.strptime(mensaje.sent.strip(), store.FMT).timestamp()
                except (AttributeError, ValueError):
                    continue
                if when > inicio:
                    posteriores.append((buzon, mensaje.id, mensaje.text or ""))
        try:
            filas = [json.loads(l) for l in
                     open(os.path.join(root, ".hechos.jsonl"), encoding="utf-8").read().splitlines()]
        except OSError:
            filas = []
        mids = [(f.get("mid"), f.get("buzon")) for f in filas if isinstance(f, dict)
                and f.get("hecho") and f.get("objeto") == objeto and f.get("head") == sha]
        devoluciones = []
        if sha:
            from messaging import store as origen  # diferido: store importa este módulo
            from core import records
            from wakeup import wake_core  # diferido: permitido por capas
            # Default de relay-config::Topes; el binario siempre lo trae, salvo fail-open.
            vivo_min = float(origen.topes_de(root).get("pm_vivo_min", 10))
            ahora = time.time()
            for pid, datos, _path in records.recibos(root):
                if datos.get("pr_head") != sha and datos.get("commit") != sha:
                    continue
                if not records.deriva_returned(datos, False):
                    continue
                pm = datos.get("pm")
                despertar = wake_core.ultimo_despertar(root, pm)
                if despertar is not None and ahora - despertar < vivo_min * 60:
                    devoluciones.append((pid, pm, True))
        return _llamar({"op": "resuelto.hecho_curso", "referencia": ref,
                        "posteriores": posteriores, "mids": mids,
                        "devoluciones": devoluciones}).get("evidencia")
    except Exception:
        return None  # fail-open: ante duda se avisa


def _marcar(root: str, buzon: str, mensaje, evidencia: str) -> None:
    """Marca el original leído con la nota, sin enviar nada nuevo."""
    if getattr(mensaje, "unread", False):
        import messaging.mailbox as inbox  # diferido: inbox consulta este módulo desde `diagnostico`
        inbox.ack(root, buzon, [mensaje.id], when=f"resuelto: {evidencia}")


def revisar(root: str, pares, *, marcar: bool = True,
            consultar=None, memo: dict | None = None,
            red: bool = True, en_curso=None) -> tuple[list, list]:
    """(vigentes, resueltos) de `pares` = (buzon, mensaje).

    Cada mensaje se consulta antes de avisar: si su referencia ya se resolvió,
    no vuelve a enviarse y el original queda leído con la nota. `marcar=False`
    es para proyecciones de solo lectura, que solo ocultan lo resuelto. Un
    `memo` compartido limita la red a una consulta por PR por pasada; `red=False`
    la elimina del todo en la proyección.
    """
    memo = memo if isinstance(memo, dict) else {}
    consultar = consultar or (lambda ref, *, root: hecho_resuelto(
        ref, root=root, memo=memo, red=red))
    if en_curso is None:
        en_curso = hecho_en_curso
    vigentes: list = []
    resueltos: list = []
    for buzon, mensaje in pares:
        ref = referencia_de(getattr(mensaje, "text", ""))
        evidencia = consultar(ref, root=root)
        if not evidencia:
            evidencia = en_curso(ref, desde=getattr(mensaje, "sent", None), root=root)
        if evidencia:
            if marcar:
                _marcar(root, buzon, mensaje, evidencia)
            resueltos.append((buzon, mensaje, evidencia))
        else:
            vigentes.append((buzon, mensaje))
    return vigentes, resueltos
