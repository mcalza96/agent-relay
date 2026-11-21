#!/usr/bin/env python3
"""Registro de revisiones del PR: aceptación del PO y técnica de claude.

FLUJO-PR-CANONICO (puntos 1-4): el PM registra el PR y avisa al PO; el PO
hace la aceptación y, solo si aprueba, la reenvía a claude; claude hace la
revisión técnica. Cada parte queda en `<gestion>/.sesiones/revisiones.jsonl`
(append atómico, como gates.jsonl) y `mergear` solo mergea el head exacto con
gate ok + par ok. La revisión es secuencial: la técnica exige una aceptación
ok previa para ese PR y ese head. Un head nuevo invalida las filas del
anterior, salvo que difiera solo por un merge limpio de origin/main (auto-sync
de registrar-pr, nota de claude: sin cambios propios de la línea).
"""
from __future__ import annotations

from pathlib import Path
from datetime import datetime
import json
import os
import re

from .nucleo import _ancestor, git


REVISIONES = "revisiones.jsonl"
PARTES = ("aceptacion", "tecnica")
VEREDICTOS = ("ok", "devuelto")
# Punto 1: cada parte tiene un único dueño. El rol sale de AGENT_RELAY_BUZON
# o de --por, que debe ser coherente con él.
DUENO_PARTE = {"aceptacion": "PO", "tecnica": "claude"}
SHA = re.compile(r"[0-9a-f]{40}")


def _ruta(root: str) -> Path:
    """`<gestion>/.sesiones/revisiones.jsonl` (root es el inbox)."""
    return Path(root).resolve().parent / ".sesiones" / REVISIONES


def _leer(root: str) -> list:
    try:
        texto = _ruta(root).read_text(encoding="utf-8")
    except OSError:
        return []
    filas = []
    for linea in texto.splitlines():
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict):
            filas.append(fila)
    return filas


def _agregar(root: str, fila: dict) -> None:
    """Append atómico de una fila (como gates.jsonl). Si falla, la revisión no queda."""
    ruta = _ruta(root)
    ruta.parent.mkdir(parents=True, exist_ok=True)
    with open(ruta, "a", encoding="utf-8") as f:
        f.write(json.dumps(fila, ensure_ascii=False) + "\n")
        f.flush()
        os.fsync(f.fileno())


def _rol(por: str | None = None) -> str:
    """Rol efectivo: --por o AGENT_RELAY_BUZON, coherentes si vienen ambos."""
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    por = (por or "").strip()
    if por and env and por != env:
        raise ValueError(f"--por {por} no coincide con AGENT_RELAY_BUZON={env}; "
                         "la revisión la registra el dueño de la parte")
    rol = por or env
    if not rol:
        raise ValueError("revisión sin rol: fija AGENT_RELAY_BUZON o pasa --por PO|claude")
    return rol


def _ultima(filas: list, pr: int, head: str, parte: str) -> dict | None:
    """Última fila de esa parte para ese PR y ese head, o None."""
    for fila in reversed(filas):
        if fila.get("pr") == pr and fila.get("head") == head and fila.get("parte") == parte:
            return fila
    return None


def registrar(root: str, pr: int, head: str, parte: str, veredicto: str,
               por: str | None = None, nota: str | None = None) -> dict:
    """Registra una parte de la revisión y devuelve la fila.

    Punto 1 (punto único) + punto 2 (secuencial): la `aceptacion` solo la
    registra el PO y la `tecnica` solo claude; la técnica falla sin una
    `aceptacion ok` previa para ese PR y ese head.
    """
    try:
        pr = int(pr)
    except (TypeError, ValueError):
        raise ValueError("revisión exige --pr entero")
    if pr <= 0:
        raise ValueError("revisión exige --pr entero positivo")
    head = (head or "").strip().lower()
    if not SHA.fullmatch(head):
        raise ValueError("revisión exige --head con el sha completo (40 hex)")
    if parte not in PARTES:
        raise ValueError(f"revisión exige --parte {'|'.join(PARTES)}")
    if veredicto not in VEREDICTOS:
        raise ValueError(f"revisión exige --veredicto {'|'.join(VEREDICTOS)}")
    rol = _rol(por)
    dueno = DUENO_PARTE[parte]
    if rol != dueno:
        raise ValueError(f"la parte {parte} solo la registra {dueno} (viene de {rol}); "
                         "no se registra")
    if parte == "tecnica":
        acc = _ultima(_leer(root), pr, head, "aceptacion")
        if acc is None or acc.get("veredicto") != "ok":
            raise ValueError(f"la técnica de claude exige una aceptación ok del PO para el PR #{pr} "
                             f"sobre {head[:12]}; no se registra")
    fila = {"fecha": datetime.now().astimezone().isoformat(timespec="seconds"),
            "pr": pr, "head": head, "parte": parte, "veredicto": veredicto, "por": rol}
    if (nota or "").strip():
        fila["nota"] = nota.strip()
    _agregar(root, fila)
    return fila


def _mismo_que_autosync(project: str, main: str | None, viejo: str, nuevo: str) -> bool:
    """True si el head nuevo difiere del revisado solo por un merge limpio de origin/main.

    Nota de claude: sin cambios propios de la línea. Mecánica: el viejo es
    ancestro del nuevo y, en la primera ascendencia entre ambos, no hay
    commits propios (todo merge trae un segundo padre que ya está en
    origin/main). Ante cualquier duda o falla de git, False (revisión nueva).
    """
    if viejo == nuevo:
        return True
    if main is None:
        return False
    try:
        if not _ancestor(project, viejo, nuevo):
            return False
        salida = git(project, "log", "--first-parent", "--format=%H %P", f"{viejo}..{nuevo}")
    except ValueError:
        return False
    if not salida.strip():
        return True
    for linea in salida.splitlines():
        partes = linea.split()
        if len(partes) < 3:
            return False  # commit propio (un solo padre)
        try:
            for padre in partes[2:]:
                if not _ancestor(project, padre, main):
                    return False
        except ValueError:
            return False
    return True


def _heads_con_par(filas: list, pr: int, excluir: str | None = None) -> list:
    """Heads con par ok (aceptación ok + técnica ok), del más reciente al más viejo."""
    vistos = []
    for fila in reversed(filas):
        head = fila.get("head")
        if not isinstance(head, str) or fila.get("pr") != pr or head == excluir or head in vistos:
            continue
        acc = _ultima(filas, pr, head, "aceptacion")
        tec = _ultima(filas, pr, head, "tecnica")
        if acc is not None and acc.get("veredicto") == "ok" and tec is not None and tec.get("veredicto") == "ok":
            vistos.append(head)
    return vistos


def _exigir_par(root: str, project: str, pr: int, head: str) -> dict:
    """Punto 3: el par ok sobre el head exacto (o heredado por auto-sync limpio).

    Devuelve la fila de aceptación vigente (trae la nota que autoriza
    --candados-ok). Si falta algo, rechaza en segundos nombrando qué falta y
    quién lo debe: aceptación al PO, técnica a claude, head nuevo al PO para
    re-aceptar. Punto 4: el head exacto manda; el anterior solo vale por
    auto-sync limpio de origin/main. El gate ok sobre el head exacto lo exige
    `_merge_pr` (al día o vía sin-regate); aquí no se duplica para no
    sombrear sus motivos.
    """
    filas = [f for f in _leer(root) if f.get("pr") == pr]
    acc = _ultima(filas, pr, head, "aceptacion")
    tec = _ultima(filas, pr, head, "tecnica")
    if (acc is not None and acc.get("veredicto") == "ok"
            and tec is not None and tec.get("veredicto") == "ok"):
        return acc
    main = None
    try:
        git(project, "fetch", "origin", "main")
        main = git(project, "rev-parse", "refs/remotes/origin/main")
    except ValueError:
        main = None
    for viejo in _heads_con_par(filas, pr, excluir=head):
        if _mismo_que_autosync(project, main, viejo, head):
            return _ultima(filas, pr, viejo, "aceptacion")
    if acc is None:
        detalle = ""
        viejos = _heads_con_par(filas, pr)
        if viejos:
            detalle = (f" (el head cambió desde {viejos[0][:12]} con cambios propios: "
                       "la revisión anterior no vale)")
        raise ValueError(f"el PR #{pr} no trae aceptación del PO sobre el head {head[:12]}{detalle}: "
                         f"el PO acepta con `dev_worktree.py revision <inbox> --pr {pr} --head {head} "
                         "--parte aceptacion --veredicto ok` y repite; no se mergeó")
    if acc.get("veredicto") != "ok":
        raise ValueError(f"la aceptación del PO devolvió el PR #{pr} sobre {head[:12]}: "
                         "el PO corrige o re-acepta el head nuevo y repite; no se mergeó")
    raise ValueError(f"el PR #{pr} trae aceptación ok pero sin técnica de claude sobre {head[:12]}: "
                     "el PO reenvía la aceptación a claude y repite tras su OK; no se mergeó")


def _dejar_fila_merge(root: str, pr: int, head: str, sha: str) -> bool:
    """Punto 6: deja la fila con el sha de main. Idempotente (reintento no duplica)."""
    for fila in _leer(root):
        if (fila.get("pr") == pr and fila.get("parte") == "merge"
                and fila.get("integrado") == sha):
            return False
    _agregar(root, {"fecha": datetime.now().astimezone().isoformat(timespec="seconds"),
                    "pr": pr, "head": head, "parte": "merge", "veredicto": "ok",
                    "integrado": sha})
    return True
