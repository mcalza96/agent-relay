#!/usr/bin/env python3
"""Registro de PR y helpers de preview previo al merge."""
from __future__ import annotations

from pathlib import Path
import json
import os
import re
import sys
from .gate import GATES, _gate_registro, _previa_fusion, _rojo_sin_fix, _traer_revision
from .lineas import _line_requests, sync_line
from .nucleo import DECISIONES, _ancestor, _commit, _entry, _integrated, _reporte, _ruta_ticket, _seccion, git, line, receipt



def _avisar_pr_al_po(root: str, entry: dict, data: dict) -> str | None:
    """El aviso «PR listo» al PO lo emite registrar-pr, no el PM a mano (dueño, 2026-11-13).

    Usa el mismo token que pr_watch, que así lo reconoce como entregado y no lo duplica.
    Idempotente: un segundo registrar-pr del mismo head no vuelve a avisar.
    """
    import inbox
    import pr_watch
    token = f"[pr:{data['pr_repo']}#{data['pr']}@{data['pr_head']}]"
    if pr_watch._already_delivered(Path(root), token):
        return None
    reporte = _reporte(entry)
    mirar = _seccion(reporte, "Qué mirar con sesión")
    decisiones = _seccion(reporte, DECISIONES)
    if decisiones and re.fullmatch(r"(?i)ningun[ao]\.?", decisiones):
        decisiones = None
    if entry.get("linea"):
        # T-CONGELA (E4: anuncio parcial con 4 tickets en la línea): el aviso
        # lista TODOS los pedidos de la línea, no solo el que registra.
        pedidos = sorted(d["id"] for d in _line_requests(root, entry["linea"]) if d.get("id"))
        alcance = f"(pedidos {', '.join(pedidos)}, " if pedidos else f"(pedido {entry['id']}, "
    else:
        alcance = f"(pedido {entry['id']}, "
    texto = (f"[encargo] PR listo para revisión: https://github.com/{data['pr_repo']}/pull/{data['pr']} "
             f"{alcance}head {data['pr_head'][:12]}, revisado por {entry.get('pm') or 'el PM'}). "
             f"Reporte: {reporte or 'sin ticket en gestión'}. "
             + (f"Decisiones fuera del ticket: {decisiones} " if decisiones else "")
             + (f"Qué mirar con sesión: {mirar} " if mirar else "")
             + f"Preview: python3 {Path(__file__).resolve()} preview {root} --pr {data['pr']}. "
             f"Este aviso no autoriza el merge. {token}")
    return inbox.send(root, "PO", "registrar-pr", texto)



def _pr_viejo_cerrado_sin_mergear(entry: dict, viejo: int, repo: str) -> bool:
    """El PR viejo está CLOSED y sin mergear en GitHub (vía pr_watch).

    pull_identity descarta el estado y _merged_pull solo ve merges: no hay
    detector que devuelva el estado sin filtrar, así que se lee el mismo
    endpoint `pulls/{n}` con el transporte de pr_watch (`_gh`); la pertenencia
    al repositorio de origin ya la validó pull_identity antes de llamar aquí.
    """
    import pr_watch
    raw = json.loads(pr_watch._gh(entry["project"], "api", f"repos/{repo}/pulls/{viejo}"))
    if not isinstance(raw, dict):
        raise ValueError("respuesta de PR inválida")
    return (raw.get("state") == "closed" and raw.get("merged") is not True
            and not raw.get("merged_at"))



def _pr_registration(entry: dict, data: dict, pr: int, sha: str | None = None,
                     branch: str | None = None, *, require_open: bool = False) -> dict:
    import pr_watch
    if any(data.get(key) != entry.get(key) for key in
           ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega no corresponde al lanzamiento")
    if data.get("status") != "delivered":
        raise ValueError("solo una entrega pendiente admite registrar PR o preview")
    reemplazo = None
    if "pr" in data and data["pr"] != pr:
        viejo = data["pr"]
        repo_viejo = pr_watch.pull_identity(entry["project"], viejo)["pr_repo"]
        if not _pr_viejo_cerrado_sin_mergear(entry, viejo, repo_viejo):
            raise ValueError(f"cierra el PR #{viejo} primero; "
                             "ya existe un PR distinto registrado y no se sobrescribe")
        reemplazo = viejo
    observed = (pr_watch.pull_identity(entry["project"], pr, require_open=True)
                if require_open else pr_watch.pull_identity(entry["project"], pr))
    if reemplazo is not None:
        observed["pr_reemplazado"] = reemplazo
    if data.get("pr_repo", observed["pr_repo"]).lower() != observed["pr_repo"].lower():
        raise ValueError("ya existe otro repositorio registrado; no se sobrescribe")
    git(entry["project"], "check-ref-format", "--branch", observed["pr_branch"])
    if branch is not None and branch != observed["pr_branch"]:
        raise ValueError("la rama indicada no corresponde al PR real")
    if sha is not None and _commit(entry["project"], sha) != observed["pr_head"]:
        raise ValueError("el SHA revisado no corresponde al head real del PR")
    if data.get("reubicando"):
        raise ValueError("reubicación en curso; termina con reubicar --continuar o --abortar")
    if require_open:
        # El PM verificó la entrega al registrar este HEAD. Aquí se comprueba su vigencia.
        if data.get("pr_head") != observed["pr_head"]:
            raise ValueError("el head del PR cambió o falta; el PM debe registrar-pr tras revisarlo")
        return observed
    pr_head = _commit(entry["project"], observed["pr_head"])
    try:
        _integrated(entry, pr_head, data["commit"])
    except ValueError as exc:
        if entry.get("linea"):
            raise ValueError(
                f"el head del PR no contiene la entrega {entry['id']}; intégrala a la línea "
                f"{entry['linea']} con `dev_worktree.py integrar` y registra el PR por línea con "
                f"`dev_worktree.py registrar-pr --linea {entry['linea']}`") from exc
        raise ValueError("el head del PR no contiene la entrega; reubícala con dev_worktree.py reubicar "
                         "y abre el PR desde la rama del pedido") from exc
    return observed



def _exigir_linea_solo_codigo(root: str, name: str) -> None:
    """Candado LINEA-SOLO-CODIGO (dueño vía claude M-697 punto 3, PO M-73): la línea
    solo trae integrar, sincronizar o revertir. Todo otro commit directo en la rama
    se rechaza en `registrar-pr --linea`, no en el guard.

    Solo mira la primera ascendencia (`--first-parent`): los commits de main que
    trae `linea sincronizar` entran por el segundo padre y no se revisan. `Reintegra`
    la genera el mismo `integrate` al retomar tras una pausa, así que cuenta como
    integrar.
    """
    ln = line(root, name)
    project = ln["project"]
    head = git(project, "rev-parse", f"refs/heads/{ln['branch']}")
    base = ln["base"]
    if head == base:
        return
    if not _ancestor(project, base, head):
        raise ValueError(
            f"la línea {name} no desciende de su base {base[:12]}: ábrela de nuevo e integra "
            f"solo con `dev_worktree.py integrar` y `dev_worktree.py linea sincronizar`, y repite "
            f"`dev_worktree.py registrar-pr --linea {name} --pr <n> --sha <nuevo-head>`")
    for row in git(project, "log", "--first-parent", "--format=%H %s", f"{base}..{head}").splitlines():
        sha, _, subject = row.partition(" ")
        if subject.startswith(("Integra ", "Reintegra ", "Sincroniza ", "Revierte integra ")):
            continue
        raise ValueError(
            f"la línea {name} trae un commit directo {sha[:12]} («{subject}»): solo se admite "
            f"`Integra ... en {ln['branch']}`, `Sincroniza {ln['branch']} con main ...` o "
            f"`Revierte integra ...`. Saca el commit de {ln['branch']} (revierte el commit directo "
            f"o rehace la línea) e integra solo con `dev_worktree.py integrar` y "
            f"`dev_worktree.py linea sincronizar`, y repite "
            f"`dev_worktree.py registrar-pr --linea {name} --pr <n> --sha <nuevo-head>`")



def _autosincronizar(root: str, entry: dict, pr: int, observado: dict) -> dict:
    """Punto 7.1: head atrás sin conflicto → trae origin/main a la línea y devuelve la identidad re-observada.

    El merge es `--no-ff` en el worktree de la línea (nunca reescribe SHA
    integrados) + push, igual que `linea sincronizar` a mano. Solo líneas: el
    pedido suelto no tiene worktree propio del PM para fusionar.
    """
    import pr_watch
    res = sync_line(root, entry["linea"])
    git(entry["project"], "push", "origin", line(root, entry["linea"])["branch"])
    nuevo = pr_watch.pull_identity(entry["project"], pr)
    if nuevo["pr_head"] != res["head"]:
        raise ValueError(f"el head del PR #{pr} cambió tras sincronizar (local {res['head'][:12]}, "
                         f"remoto {nuevo['pr_head'][:12]}); revisa y repite registrar-pr; no se registra")
    return nuevo



def _estado_gate_head(project: str, pr: int, head: str) -> str | None:
    """ok | rojo | None: veredicto del gate sobre el head actual del otro PR.

    Última fila de gate con veredicto (etapa None: ok|rojo|tope; etapa
    incremental: ok-incremental|rojo|tope) para ese (proyecto, pr, sha) en
    `<gestion>/.sesiones/gates.jsonl` — el mismo criterio de `_gate_base_de`.
    Sin filas el head es nuevo y el PM está corrigiendo. Total: sin archivo o
    ilegible → None (no bloquea, igual que lo no verificable).
    """
    import gestion
    ruta = Path(gestion.raiz_gestion(project)) / ".sesiones" / GATES
    try:
        lineas = ruta.read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    nombre = os.path.basename(os.path.abspath(project))
    estado = None
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if fila.get("proyecto") != nombre or fila.get("pr") != pr:
            continue
        if fila.get("sha") != head:
            continue
        if fila.get("etapa") is None:
            if fila.get("resultado") not in ("ok", "rojo", "tope"):
                continue
        elif fila.get("etapa") == "incremental":
            if fila.get("resultado") not in ("ok-incremental", "rojo", "tope"):
                continue
        else:
            continue
        estado = "ok" if fila.get("resultado") in ("ok", "ok-incremental") else "rojo"
    return estado



def _devuelto_en_tablero(root: str, project: str, pr: int) -> bool:
    """True si CUALQUIERA de los tickets de ese PR está en `returned`.

    M-1670: la devolución no se lee de `.sesiones/revisiones.jsonl` (no existe;
    FLUJO-PR-CANONICO recién lanzado, sin esquema que adivinar). Se juntan TODOS
    los tickets de los deliveries con `pr` (ticket del delivery, o el prefijo
    del id antes de `--`) y se lee la fila de cada uno (`epic-*/STATUS.md`) con
    `status.estado_de`: un PR con una parte devuelta no entra tal como está.
    Si no se resuelve ningún ticket con fila única legible → False: este motivo
    no levanta el bloqueo (conservador).
    """
    import cierre_auto
    import gestion
    import status
    tickets = set()
    for path in sorted((Path(root) / ".lanzar").glob("*.delivery")):
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        if not isinstance(data, dict):
            continue
        otro = data.get("pr")
        if not isinstance(otro, int) or isinstance(otro, bool) or otro != pr:
            continue
        ticket = data.get("ticket")
        if not isinstance(ticket, str) or not ticket:
            ticket = cierre_auto.ticket_de_pedido(data.get("id") or "")
        if not ticket:
            continue
        tickets.add(ticket)
    if not tickets:
        return False
    for ticket in sorted(tickets):
        filas = cierre_auto._filas(gestion.raiz_gestion(project), ticket)
        if len(filas) != 1:
            continue  # sin fila única legible: ese ticket no decide
        if status.estado_de(filas[0][2][3]) == "returned":
            return True
    return False  # nadie en returned (o nadie resoluble): sigue bloqueando



def _solapado_con_otro_pr(root: str, entry: dict, project: str, pr: int, head: str, main: str) -> tuple | None:
    """(otro_pr, [archivos]) si otro PR registrado y abierto toca los mismos archivos, o None.

    Punto 7.2: evita gates perdidos en paralelo (PR 137/138: dos gates sobre
    los mismos archivos, uno perdido de antemano). Barato: un `gh` por
    candidato + diffs locales por merge-base; sin suites. Solo deliveries
    pendientes con otro PR; la propia línea se mueve junta y no se bloquea a
    sí misma; lo cerrado o no verificable no bloquea.

    SOLAPE-ETERNO: solo bloquea un PR **en vuelo** hacia main. Para su head
    actual hay un gate ok (fila ok|ok-incremental en gates.jsonl) y ninguna
    fila del tablero de sus tickets está en `returned` (M-1670/M-1720: la
    devolución se lee del tablero con `status.estado_de`, no de
    revisiones.jsonl; cualquiera devuelto saca al PR de vuelo). Gate rojo o
    head nuevo sin gate no bloquean (el PM está corrigiendo).
    """
    import pr_watch
    try:
        base_propia = git(project, "merge-base", main, head)
    except ValueError:
        return None
    propios = {l for l in git(project, "diff", "--name-only", "--no-renames",
                               base_propia, head).splitlines() if l.strip()}
    if not propios:
        return None
    for path in sorted((Path(root) / ".lanzar").glob("*.delivery")):
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        otro = data.get("pr")
        if not isinstance(otro, int) or isinstance(otro, bool) or otro == pr:
            continue
        if data.get("status") != "delivered":
            continue
        if data.get("linea") is not None and data.get("linea") == entry.get("linea"):
            continue
        try:
            identidad = pr_watch.pull_identity(project, otro, require_open=True)
            if _estado_gate_head(project, otro, identidad["pr_head"]) != "ok":
                continue  # gate rojo o head nuevo sin gate: el PM está corrigiendo
            if _devuelto_en_tablero(root, project, otro):
                continue  # fila del tablero en returned: devuelto, no está en vuelo
            base_otra = git(project, "merge-base", main, identidad["pr_head"])
        except ValueError:
            continue
        solape = sorted(propios & {l for l in git(
            project, "diff", "--name-only", "--no-renames",
            base_otra, identidad["pr_head"]).splitlines() if l.strip()})
        if solape:
            return otro, solape
    return None



def register_pr(root: str, request_id: str, pr: int, sha: str, *, via_linea: bool = False,
                 sin_rojo: str | None = None) -> dict:
    import inbox
    import despliegue
    import focus
    import pr_watch
    # GATE-FUERA-CANDADO: el gate (suite de minutos), la observación del PR y el
    # cupo (red: gh) corren FUERA del candado; retenerlo aquí frenaba todo el
    # sistema (194 lanzar.py en espera). Dentro solo se revalida y se escribe.
    entry = _entry(root, request_id)
    if entry.get("linea") and not via_linea:
        raise ValueError(
            f"el pedido {request_id} está en la línea {entry['linea']}: no se registra PR por pedido; "
            f"el PM integra y abre un solo PR por línea: python3 {Path(__file__).resolve()} "
            f"registrar-pr {root} --linea {entry['linea']} --pr {pr} --sha {sha}")
    if via_linea and entry.get("linea"):
        _exigir_linea_solo_codigo(root, entry["linea"])
    path = receipt(root, request_id)
    data = json.loads(path.read_text())
    ajenos = [i for i in _pedidos_de_pr(root, pr) if i != request_id
              and (entry.get("linea") is None or _entry(root, i).get("linea") != entry.get("linea"))]
    if ajenos:
        # 2026-11-17 (M-49): MULTI-01 y MULTI-02 registraron el PR 121 y mergear quedó trabado.
        raise ValueError(f"PR #{pr} ya lo registra el pedido {ajenos[0]}; descarta uno de los dos "
                         "o junta los pedidos en una línea")
    observado = _pr_registration(entry, data, pr, sha)
    # Punto 7.1 (auto-sync): el head tiene que contener origin/main. Si atrasa
    # y la fusión no tiene conflicto, se sincroniza la línea con main (merge +
    # push) y se registra el head resultante. Con conflicto se rechaza en
    # segundos con la lista de archivos, sin gate. El pedido suelto no tiene
    # worktree propio del PM para fusionar: mantiene el rechazo con remedio.
    git(entry["project"], "fetch", "origin", "main")
    _traer_revision(entry["project"], pr, observado["pr_head"])
    main = git(entry["project"], "rev-parse", "refs/remotes/origin/main")
    via = f"--linea {entry['linea']}" if entry.get("linea") else f"--pedido {request_id}"
    if not _ancestor(entry["project"], main, observado["pr_head"]):
        limpia, _, archivos = _previa_fusion(entry["project"], main, observado["pr_head"])
        if not limpia:
            lista = ", ".join(archivos) if archivos else "sin archivos listados"
            raise ValueError(
                f"registrar-pr no registra el PR #{pr}: atrasa origin/main con conflicto "
                f"en ({lista}). Resuélvelo en la línea y repite con `dev_worktree.py "
                f"registrar-pr {root} {via} --pr {pr} --sha <nuevo-head>`; no se corre el gate")
        if not entry.get("linea"):
            raise ValueError(
                f"registrar-pr no registra el PR #{pr}: su head {observado['pr_head'][:12]} no contiene "
                "origin/main. Reubica el pedido con `dev_worktree.py reubicar` y abre el PR desde la rama "
                f"del pedido, después vuelve a registrar con `dev_worktree.py registrar-pr {root} {via} "
                f"--pr {pr} --sha <nuevo-head>`; no se registra")
        observado = _autosincronizar(root, entry, pr, observado)
    # Punto 7.2 (espera por solapamiento): otro PR registrado y abierto sobre
    # los mismos archivos → rechazo rápido sin gate (sin encolar: no se agrega
    # un proceso vivo esperando).
    solapado = _solapado_con_otro_pr(root, entry, entry["project"], pr,
                                     observado["pr_head"], main)
    if solapado is not None:
        otro, solape = solapado
        lista = ", ".join(solape)
        raise ValueError(
            f"registrar-pr no registra el PR #{pr}: solapa archivos con el PR #{otro} registrado "
            f"y abierto (archivos: {lista}): espera el merge de PR {otro} (archivos: {lista}), "
            "sincroniza y re-registra; no se corre el gate")
    try:
        excepcion = _rojo_sin_fix(entry["project"], main, observado["pr_head"],
                                  ticket=entry.get("ticket"), pr=pr, sin_rojo=sin_rojo)
    except ValueError as exc:
        via = f"--linea {entry['linea']}" if entry.get("linea") else f"--pedido {request_id}"
        raise ValueError(
            f"registrar-pr no registra el PR #{pr}: {exc} Repite con "
            f"`dev_worktree.py registrar-pr {root} {via} --pr {pr} "
            "--sha <nuevo-head>`") from exc
    try:
        # Punto 6 (gate incremental) + MERGE-SIN-REGATE (gate_base/G): suite
        # completa o solo los módulos afectados, con G registrado en la fila.
        _gate_registro(entry["project"], observado["pr_head"], data.get("pr_head"),
                       ticket=entry.get("ticket"), pr=pr, gate_base=main,
                       clase=focus.clase_ticket(_ruta_ticket(entry)))
    except ValueError as exc:
        # GATE-CACHE (dueño, vía claude M-266): registrar-pr corre el gate sobre el head
        # exacto; en rojo no registra. El verde queda en la caché por árbol
        # (scrum-gate-verde) y el cierre lo reutiliza sin re-correr.
        via = f"--linea {entry['linea']}" if entry.get("linea") else f"--pedido {request_id}"
        raise ValueError(
            f"registrar-pr no registra el PR #{pr}: gate en rojo sobre "
            f"{observado['pr_head'][:12]} ({exc}). Corrige y vuelve a registrar con "
            f"`dev_worktree.py registrar-pr {root} {via} --pr {pr} --sha <nuevo-head>`") from exc
    cupo = despliegue.cupo(entry["project"])
    # ROJO-EN-REGISTRO: la revalidación del head (red: gh) corre fuera del
    # candado, después del gate y antes de tomarlo; el candado no protege el
    # estado de GitHub. Dentro solo se compara y se escribe.
    revalidado = pr_watch.pull_identity(entry["project"], pr)
    with inbox.launch_lock(root):
        actual = _entry(root, request_id)
        vigente = json.loads(path.read_text())
        if any(vigente.get(key) != actual.get(key) for key in
               ("id", "project", "branch", "base", "gestion", "directory", "session")):
            raise ValueError("la entrega ya no corresponde al lanzamiento; revisa y repite "
                             "registrar-pr; no se registra")
        if vigente.get("status") != "delivered":
            raise ValueError(f"el pedido cambió de estado durante el gate (ahora {vigente.get('status')}); "
                             "revisa y repite registrar-pr; no se registra")
        if vigente != data:
            raise ValueError("el pedido cambió durante el gate; revisa y repite "
                             "registrar-pr; no se registra")
        ajenos = [i for i in _pedidos_de_pr(root, pr) if i != request_id
                  and (actual.get("linea") is None or _entry(root, i).get("linea") != actual.get("linea"))]
        if ajenos:
            raise ValueError(f"PR #{pr} ya lo registra el pedido {ajenos[0]}; descarta uno de los dos "
                             "o junta los pedidos en una línea; no se registra")
        reciente = revalidado
        if reciente["pr_head"] != observado["pr_head"]:
            raise ValueError(
                f"el head del PR #{pr} cambió durante el gate (gateado {observado['pr_head'][:12]}, "
                f"ahora {reciente['pr_head'][:12]}); revisa el nuevo head y repite "
                "registrar-pr; no se registra")
        vigente.update(observado)
        if excepcion is not None:
            vigente["sin_rojo"] = excepcion
        else:
            vigente["rojo"] = {"base": main, "head": observado["pr_head"]}
        vigente["preview_current"] = bool(vigente.get("preview") and vigente["preview"].get("sha") == vigente["pr_head"])
        vigente["cupo_despliegues"] = cupo
        inbox.write_request(str(path), vigente)
        texto = despliegue.aviso(vigente["cupo_despliegues"])
        if texto:
            print(texto, file=sys.stderr)
        mid = _avisar_pr_al_po(root, actual, vigente)
        if mid:
            print(f"aviso «PR listo» al PO: {mid}", file=sys.stderr)
        return vigente



def _preview_pr(entry, data, pr, pr_branch, *, require_open=False):
    if "pr" not in data:
        raise ValueError("el PM debe registrar-pr antes del preview")
    number = data["pr"] if pr is None else pr
    observed = _pr_registration(entry, data, number, branch=pr_branch, require_open=require_open)
    if data.get("pr_head", observed["pr_head"]) != observed["pr_head"]:
        raise ValueError("el head del PR cambió; el PM debe registrar-pr tras revisarlo")
    return observed



def _pedidos_de_pr(root: str, pr: int) -> list:
    return [d.get("id") for d in (json.loads(p.read_text()) for p in Path(root, ".lanzar").glob("*.delivery"))
            if d.get("pr") == pr and d.get("status") == "delivered"]



def _pedido_de_pr(root: str, pr: int) -> str:
    found = _pedidos_de_pr(root, pr)
    if len(found) != 1:
        raise ValueError(f"PR #{pr}: {len(found)} entregas pendientes lo registran; usa --pedido")
    return found[0]
