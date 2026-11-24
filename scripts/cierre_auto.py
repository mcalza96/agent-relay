#!/usr/bin/env python3
"""Cierra sola la fila `reported` cuyo commit entregado ya está en `origin/main`.

Decisión del dueño (2026-11-11): «que se cierre solo». El PM deja de ser el único
que escribe `closed`: el barrido (`adapters/opencode/wake.py:sweep`, cada 15 min)
llama a `barrido()`, igual que hoy llama a `reap_finished`, y un fallo aquí nunca
detiene el barrido.

Fuente de verdad: los recibos `inbox/.lanzar/*.delivery`. El id del pedido lo arma
`inbox.lanzar` como `<ticket>--<pm>--<sello>-<pid>`, así que el ticket es el
prefijo antes del primer `--`. Por cada recibo con `commit` se trae `origin` una
vez por proyecto y por barrido, y se comprueba
`git merge-base --is-ancestor <commit> origin/main`.

Solo se toca la celda de estado, y solo si es exactamente `reported` (o `reported`
con sufijo). Otros estados (`pending`, `in progress`, `returned`, `closed…`,
`deferred`) no se tocan, y con el ID duplicado entre los STATUS activos no se
cierra ninguna. El retiro de worktree/rama sigue siendo `dev_worktree.py cerrar`;
esto solo mueve la fila. No hace commit en el repo de gestión.
"""
from __future__ import annotations

import argparse
import datetime
import glob
import json
import os
import re
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gestion  # noqa: E402
import inbox  # noqa: E402
import roles  # noqa: E402

TICKET_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
SHA_RE = re.compile(r"[0-9a-fA-F]{7,40}\Z")
CELDA = re.compile(r"(?<!\\)\|")  # la fila puede traer \| escapados
PM_RE = re.compile(r"PM-[\w.-]+")


def ticket_de_pedido(pedido_id: str) -> str | None:
    """El ticket es el prefijo del id antes del primer `--` (así lo arma
    `inbox.lanzar`: `<ticket>--<pm>--<sello>-<pid>`)."""
    ticket = (pedido_id or "").split("--", 1)[0]
    return ticket if TICKET_RE.fullmatch(ticket) else None


def pm_de_pedido(pedido_id: str) -> str | None:
    """El PM dueño es el segundo tramo del id (`<ticket>--<pm>--…`)."""
    partes = (pedido_id or "").split("--")
    if len(partes) >= 2 and inbox.NAME.match(partes[1]):
        return partes[1]
    return None


def _celdas(linea: str) -> list[str] | None:
    texto = linea.strip()
    if not texto.startswith("|"):
        return None
    partes = [c.strip() for c in CELDA.split(texto)]
    if partes and partes[0] == "":
        partes = partes[1:]
    if partes and partes[-1] == "":
        partes = partes[:-1]
    return partes


def _es_reported(estado: str) -> bool:
    estado = estado.strip()
    return estado == "reported" or estado.startswith("reported ") or estado.startswith("reported(")


def _filas(gr: str, ticket: str) -> list[tuple[str, int, list[str]]]:
    """Filas `| <ticket> …` en los STATUS activos (`epic-*/STATUS.md`;
    nunca `STATUS-archivo.md`)."""
    halladas: list[tuple[str, int, list[str]]] = []
    for ruta in sorted(glob.glob(os.path.join(gr, "epic-*", "STATUS.md"))):
        try:
            with open(ruta, encoding="utf-8") as f:
                texto = f.read()
        except OSError:
            continue
        for i, linea in enumerate(texto.split("\n")):
            celdas = _celdas(linea)
            if not celdas or len(celdas) < 4:
                continue
            primera = celdas[0]
            if primera == ticket or primera.startswith(ticket + " "):
                halladas.append((ruta, i, celdas))
    return halladas


def _buzon(root: str, celdas: list[str], pedido: str) -> str:
    """Buzón del PM dueño de la fila; PO si no se puede determinar."""
    existentes = {inbox.plain(nombre): nombre for nombre in inbox.mailboxes(root)}
    candidatos: list[str] = []
    if len(celdas) > 4:
        candidatos += PM_RE.findall(celdas[4])
    pm = pm_de_pedido(pedido)
    if pm:
        candidatos.append(pm)
    for candidato in candidatos:
        real = existentes.get(inbox.plain(candidato))
        if real:
            return real
    return roles.po(root)


def escribir_estado(ruta: str, ticket: str, nuevo_estado: str, vigente=None,
                    actualizado: str | None = None) -> str:
    """Reemplaza solo la celda de estado (y la de `Updated` si viene `actualizado`) con
    escritura atómica (temporal + rename), si el estado vigente cumple `vigente` (por defecto
    `reported`). Relee justo antes de escribir: si el archivo cambió, no escribe.
    Retorna `ok`, `cambio` o `error`."""
    vigente = vigente or _es_reported
    try:
        with open(ruta, encoding="utf-8") as f:
            antes = f.read()
    except OSError:
        return "error"
    lineas = antes.split("\n")
    objetivo = None
    for i, linea in enumerate(lineas):
        celdas = _celdas(linea)
        if not celdas or len(celdas) < 4:
            continue
        if celdas[0] == ticket or celdas[0].startswith(ticket + " "):
            if objetivo is not None:
                return "cambio"  # apareció un duplicado a último minuto
            objetivo = (i, celdas)
    if objetivo is None:
        return "cambio"
    i, celdas = objetivo
    if not vigente(celdas[3]):
        return "cambio"  # otro proceso movió la fila
    celdas[3] = nuevo_estado
    if actualizado and len(celdas) > 6:
        celdas[6] = actualizado
    lineas[i] = "| " + " | ".join(celdas) + " |"
    nuevo = "\n".join(lineas)
    try:
        with open(ruta, encoding="utf-8") as f:
            actual = f.read()
    except OSError:
        return "error"
    if actual != antes:
        return "cambio"
    tmp = f"{ruta}.tmp-cierre-{os.getpid()}"
    try:
        with open(tmp, "w", encoding="utf-8") as f:
            f.write(nuevo)
        os.replace(tmp, ruta)
    except OSError:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        return "error"
    return "ok"


def _traer(project: str, fetched: dict) -> bool:
    """Trae origin una sola vez por proyecto y por barrido."""
    if project not in fetched:
        ret = subprocess.run(["git", "-C", project, "fetch", "-q", "origin"],
                             capture_output=True).returncode if project else 1
        fetched[project] = (ret == 0)
    return fetched[project]


def _en_main(project: str, commit: str) -> bool | None:
    """True si commit está en origin/main, False si no, None si git falló."""
    ret = subprocess.run(["git", "-C", project, "merge-base", "--is-ancestor",
                          commit, "origin/main"], capture_output=True).returncode
    if ret == 0:
        return True
    if ret == 1:
        return False
    return None


def barrido(repo: str, en_seco: bool = False, hoy: str | None = None) -> list[str]:
    """Un barrido de cierres automáticos. En seco solo informa, sin escribir
    ni avisar. Nunca levanta: un fallo se informa en una línea y se sigue."""
    lineas: list[str] = []
    try:
        gr = gestion.raiz_gestion(repo)
        root = gestion.inbox_root(repo)
    except Exception as exc:
        return [f"cierre-auto: no se pudo resolver la gestión de {repo}: {exc}"]
    if not os.path.isdir(root):
        return []
    hoy = hoy or datetime.date.today().isoformat()
    try:
        recibos = sorted(glob.glob(os.path.join(root, ".lanzar", "*.delivery")))
    except Exception:
        recibos = []
    por_ticket: dict[str, list[tuple[str, str, str]]] = {}
    for ruta in recibos:
        try:
            with open(ruta, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        commit = datos.get("commit") or ""
        if not isinstance(commit, str) or not SHA_RE.fullmatch(commit):
            continue
        pedido = datos.get("id") or os.path.basename(ruta)[:-len(".delivery")]
        ticket = ticket_de_pedido(pedido)
        if not ticket:
            continue
        por_ticket.setdefault(ticket, []).append((commit, datos.get("project") or "", pedido))
    fetched: dict[str, bool] = {}
    mal_fetch: set[str] = set()
    for ticket in sorted(por_ticket):
        # Solo la entrega vigente cierra: el recibo más nuevo (el id del
        # pedido ordena por sello, igual que el relanzamiento que marca la
        # anterior como superada). Una superada en main no cierra.
        entregas = sorted(por_ticket[ticket], key=lambda e: e[2])
        sha, project, pedido = entregas[-1]
        if not _traer(project, fetched):
            if project not in mal_fetch:
                mal_fetch.add(project)
                lineas.append(f"cierre-auto: {project or '(sin proyecto)'}:"
                              " no se pudo traer origin, se omite")
            continue
        dentro = _en_main(project, sha)
        if dentro is None:
            lineas.append(f"cierre-auto: {ticket} ({sha[:8]}): git no pudo comprobar"
                          f" la ascendencia en {project}, se omite")
            continue
        if not dentro:
            superada = None
            for commit, proj, _ped in reversed(entregas[:-1]):
                if not _traer(proj, fetched):
                    if proj not in mal_fetch:
                        mal_fetch.add(proj)
                        lineas.append(f"cierre-auto: {proj or '(sin proyecto)'}:"
                                      " no se pudo traer origin, se omite")
                    continue
                if _en_main(proj, commit):
                    superada = commit
                    break
            if superada is not None:
                lineas.append(f"cierre-auto: {ticket} ({superada[:8]}): entrega superada"
                              f" en main; vigente {sha[:8]} no")
            elif en_seco:
                lineas.append(f"{ticket} ({sha[:8]}): no está en origin/main, no se toca")
            continue
        filas = _filas(gr, ticket)
        if len(filas) > 1:
            rutas = ", ".join(r for r, _, _ in filas)
            lineas.append(f"cierre-auto: {ticket}: fila duplicada en {len(filas)}"
                          f" STATUS ({rutas}), no se cierra")
            continue
        if not filas:
            if en_seco:
                lineas.append(f"{ticket} ({sha[:8]} en origin/main): sin fila en STATUS"
                              " activos, no se toca")
            continue
        ruta, _, celdas = filas[0]
        if not _es_reported(celdas[3]):
            if en_seco:
                lineas.append(f"{ticket} ({sha[:8]} en origin/main): fila ya en"
                              f" {celdas[3].strip()!r}, no se toca")
            continue
        estado = f"closed (auto: {sha[:8]} en origin/main {hoy})"
        if en_seco:
            lineas.append(f"cerraría {ticket} ({sha[:8]} está en origin/main):"
                          f" fila reported en {ruta}")
            continue
        resultado = escribir_estado(ruta, ticket, estado)
        if resultado == "ok":
            buzon = _buzon(root, celdas, pedido)
            try:
                inbox.send(root, buzon, "barrido",
                           f"[aviso] [cierre-auto] {ticket} cerrado: {sha[:8]} está en origin/main.")
            except (OSError, ValueError) as exc:
                lineas.append(f"cerrada {ticket} ({sha[:8]} en origin/main, {ruta});"
                              f" aviso a {buzon} falló: {exc}")
                continue
            lineas.append(f"cerrada {ticket} ({sha[:8]} en origin/main, {ruta})")
        elif resultado == "cambio":
            lineas.append(f"cierre-auto: {ticket}: {ruta} cambió durante el barrido,"
                          " se reintenta en el próximo")
        else:
            lineas.append(f"cierre-auto: {ticket}: no se pudo escribir {ruta}, se omite")
    return lineas


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("repo", help="checkout principal de la aplicación")
    ap.add_argument("--en-seco", action="store_true",
                    help="informa qué filas cerraría y por qué, sin escribir ni avisar")
    args = ap.parse_args(argv)
    for linea in barrido(os.path.abspath(args.repo), en_seco=args.en_seco):
        print(linea)
    return 0


if __name__ == "__main__":
    sys.exit(main())
