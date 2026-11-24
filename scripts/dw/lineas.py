#!/usr/bin/env python3
"""Ramas de integración del PM (abrir, integrar, sincronizar, cerrar)."""
from __future__ import annotations

from pathlib import Path
import json
import os
import re
import subprocess
from urllib.parse import quote
from .nucleo import MARKER, _ancestor, _binding, _clean, _commit, _entry, _gitdir, _idle, _line_path, _link_modules, _main_fresco, _traer_main, git, line, metadata, receipt



TOPE_LINEA = 5  # dueño, 2026-11-10: el PR de la línea se abre al cerrarla o con 5 pedidos



def _borrar_rama_remota(project: str, rama: str) -> str | None:
    """Borra origin/<rama> solo cuando su tip está contenido en origin/main."""
    ref = f"refs/remotes/origin/{rama}"
    if subprocess.run(["git", "-C", project, "rev-parse", "--verify", ref], capture_output=True).returncode:
        return None
    remota_sha = git(project, "rev-parse", ref)
    try:
        integrada = _ancestor(project, remota_sha, git(project, "rev-parse", "refs/remotes/origin/main"))
    except ValueError:
        integrada = False
    if not integrada:
        return "rama remota con commits fuera de origin/main: no se borra"
    try:
        git(project, "push", "origin", "--delete", rama)
    except ValueError as exc:
        if "does not exist" not in str(exc) and "not found" not in str(exc).lower():
            raise
    subprocess.run(["git", "-C", project, "fetch", "origin", "--prune", "--quiet"], capture_output=True)
    return None


def _line_requests(root: str, name: str) -> list[dict]:
    found = []
    for path in sorted((Path(root) / ".lanzar").glob("*.delivery")):
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        if data.get("linea") == name and data.get("status") not in ("closed", "superseded", "descartado"):
            found.append(data)
    return found



def _pr_de_linea(root: str, name: str) -> int | None:
    """PR que congela la línea: el registrado en algún pedido pendiente de ella (T-CONGELA).

    Barato: solo lee los recibos (.delivery), sin red. La línea se descongela
    sola con el merge o el cierre (el pedido sale de `_line_requests`).
    """
    prs = sorted(d["pr"] for d in _line_requests(root, name)
                 if isinstance(d.get("pr"), int) and not isinstance(d.get("pr"), bool))
    return prs[0] if prs else None



def _pr_abierta_de_linea(root: str, name: str) -> int | None:
    """PR de la línea: la registrada en cualquier recibo de ella, o None.

    Barato y sin red: el recibo de la entrega anterior puede estar
    cerrado/descartado (rework de otro pedido de la línea) y ya no aparecer en
    `_line_requests`, pero su `pr` sigue en disco. Si ningún recibo de la línea
    registró PR, no hay PR que re-registrar y el recibo queda como hoy.
    """
    recientes = []
    for path in (Path(root) / ".lanzar").glob("*.delivery"):
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        pr = data.get("pr")
        if data.get("linea") != name or not isinstance(pr, int) or isinstance(pr, bool):
            continue
        recientes.append((path.stat().st_mtime, pr))
    return max(recientes)[1] if recientes else None



def _pr_sigue_abierta(project: str, pr: int) -> bool | None:
    """True si la PR sigue abierta para revisión, False si ya se cerró o mergeó.

    Una PR de un ciclo anterior de la línea (cerrada o mergeada) no es la PR
    de la línea: `integrate` no la re-registra (LINEA-PR-CERRADA). El rework
    de una PR en revisión sigue abierta y se re-registra igual que antes.
    None si no se pudo verificar (sin git/gh/red): se procede como antes y
    decide `register_pr`, que ya valida el head (fail-closed).
    """
    import pr_watch
    try:
        pr_watch.pull_identity(project, pr, require_open=True)
    except ValueError as exc:
        if "ya no está abierto" in str(exc):  # pr_watch.pull_identity: cerrada/mergeada
            return False
        return None
    return True



def _corrige_devuelto(entry: dict) -> bool:
    """True si el pedido corrige un ticket devuelto (su fila está en `returned`).

    El congelamiento protege un head en revisión; un ticket devuelto ya no
    está en revisión y su corrección tiene que poder entrar a la línea
    (2026-11-21: la R3 de TABLERO no se integraba porque la PR 175, que la
    devolvió, congelaba la línea). Sin gestión, ticket o fila única: False,
    y el congelamiento de siempre sigue.
    """
    import cierre_auto
    import gestion
    import status
    ticket = entry.get("ticket") or cierre_auto.ticket_de_pedido(entry.get("id") or "")
    if not entry.get("gestion") or not ticket:
        return False
    try:
        filas = cierre_auto._filas(gestion.raiz_gestion(entry["gestion"]), ticket)
    except (OSError, ValueError):
        return False
    return len(filas) == 1 and status.estado_de(filas[0][2][3]) == "returned"



def _on_line(ln: dict) -> str:
    directory = ln["directory"]
    if metadata(directory) != {key: ln[key] for key in ("id", "linea", "pm", "project", "branch", "base", "gestion", "directory")}:
        raise ValueError("metadata de la línea no coincide")
    if git(directory, "symbolic-ref", "HEAD") != f"refs/heads/{ln['branch']}":
        raise ValueError(f"el worktree de la línea no está en {ln['branch']}")
    if subprocess.run(["git", "-C", directory, "rev-parse", "-q", "--verify", "MERGE_HEAD"],
                      capture_output=True).returncode == 0:
        raise ValueError(f"merge en curso en {directory}: resuelve, haz git add y git commit, y repite")
    _clean(directory)
    return git(directory, "rev-parse", "HEAD")



def pm_line(root: str, pm: str, project: str) -> str:
    """Una línea por PM (dueño, 2026-11-12): sin --linea, el pedido va a la línea abierta del PM en
    ese proyecto, y si no tiene, se abre `pm/<pm sin PM->`. Por qué: cada entrega suelta pedía su
    propio localhost (8 encendidos de un solo PM, 73 de 92 entregas sueltas en 3 días); con la
    línea, el PM muestra todo en un solo preview, el de su worktree de línea."""
    project = os.path.realpath(project)
    mine = []
    for path in sorted((Path(root) / ".lineas").glob("*.json")):
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        if data.get("status") == "open" and data.get("pm") == pm and os.path.realpath(data.get("project", "")) == project:
            mine.append(data["linea"])
    if len(mine) > 1:
        raise ValueError(f"{pm} tiene varias líneas abiertas ({', '.join(mine)}); indica --linea")
    if mine:
        return mine[0]
    return open_line(root, re.sub(r"^pm-", "", pm.lower()), pm, project)["linea"]



def open_line(root: str, name: str, pm: str, project: str) -> dict:
    import inbox
    project = _binding(root, project)
    # GATE-FUERA-CANDADO: la red (fetch de origin/main) corre fuera del candado;
    # retenerlo aquí frenaba lanzamientos y cierres.
    base = _main_fresco(project)
    with inbox.launch_lock(root):
        path = _line_path(root, name)
        if path.is_file() and json.loads(path.read_text()).get("status") == "open":
            current = json.loads(path.read_text())
            if current["pm"] != pm or current["project"] != project:
                raise ValueError(f"la línea {name} ya es de {current['pm']}")
            return current
        # 2026-11-18: el PO creyó que «solo puede adoptar sesiones» y le pidió al dueño abrir un PM.
        # Toda línea nueva pasa por aquí (también la que abre lanzar sin --linea): un PM sin sesión
        # registrada se frena con el comando que la crea, en el momento en que hace falta.
        import pm_sessions
        if pm not in pm_sessions.registry(root):
            raise ValueError(
                f"{pm} no tiene sesión registrada en {Path(root, pm_sessions.REGISTRY)}. Créala tú, "
                f"no se le pide al dueño: python3 adapters/opencode/wake.py --pm {root} {pm} --repo {project}")
        directory = str(Path(project).parent / ".scrum-worktrees" / Path(project).name / f"linea-{name}")
        branch = f"pm/{name}"
        if Path(directory).exists():
            raise ValueError(f"ya existe {directory}")
        if subprocess.run(["git", "-C", project, "rev-parse", "-q", "--verify", f"refs/heads/{branch}"],
                          capture_output=True).returncode == 0:
            raise ValueError(f"la rama {branch} ya existe; ciérrala con cerrar --linea o elige otro nombre")
        Path(directory).parent.mkdir(parents=True, exist_ok=True)
        git(project, "worktree", "add", "-b", branch, directory, base)
        git(project, "worktree", "lock", "--reason", "línea abierta pendiente de su PR", directory)
        data = {"id": f"linea-{name}", "linea": name, "pm": pm, "project": project, "branch": branch,
                "base": base, "gestion": str(Path(root).resolve().parent), "directory": directory}
        gd = _gitdir(directory)
        assert gd is not None
        (gd / MARKER).write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
        _link_modules(project, directory)
        path.parent.mkdir(exist_ok=True)
        inbox.write_request(str(path), dict(data, status="open"))
        return dict(data, status="open")



def integrate(root: str, request_id: str, db_path: str) -> dict:
    """El PM integra una entrega verificada a su línea con merge --no-ff, en el worktree de la línea."""
    import inbox
    with inbox.launch_lock(root):
        entry = _entry(root, request_id)
        path = receipt(root, request_id)
        if not path.exists():
            raise ValueError("falta una entrega con commit")
        data = json.loads(path.read_text())
        if any(data.get(key) != entry.get(key) for key in ("id", "project", "branch", "base", "gestion", "directory", "session")):
            raise ValueError("la entrega no corresponde al lanzamiento")
        if data.get("status") != "delivered":
            raise ValueError("solo una entrega pendiente se integra a la línea")
        if not entry.get("linea"):
            raise ValueError("el pedido no se lanzó en una línea; sigue el flujo de un PR por pedido")
        _idle(root, entry, db_path)
        ln = line(root, entry["linea"])
        congelado = _pr_de_linea(root, entry["linea"])
        if congelado is not None and not _corrige_devuelto(entry):
            raise ValueError(
                f"la línea {ln['linea']} está congelada por el PR #{congelado} registrado: "
                f"no se integra hasta el merge o la cancelación del PR (ver `dev_worktree.py "
                f"cerrar {root} --linea {ln['linea']} --integrado <SHA>` tras el merge)")
        tip = _commit(entry["project"], data["commit"])
        directory = ln["directory"]
        head = git(directory, "rev-parse", "HEAD")
        if not _ancestor(entry["project"], tip, head):
            head = _on_line(ln)
            busy = [d["id"] for d in _line_requests(root, ln["linea"]) if d.get("linea_integrada")]
            if len(busy) >= TOPE_LINEA:
                raise ValueError(f"la línea {ln['linea']} llegó al tope de {TOPE_LINEA} pedidos: abre su PR, "
                                 "mergéalo y ciérrala con cerrar --linea antes de integrar más")
            done = subprocess.run(["git", "-C", directory, "merge", "--no-ff", "-m",
                                   f"Integra {entry.get('ticket', request_id)} ({request_id}) en {ln['branch']}", tip],
                                  capture_output=True, text=True)
            if done.returncode:
                raise ValueError(f"conflicto al integrar en {ln['branch']}: resuélvelo en {directory}, "
                                 "haz git add y git commit, y repite integrar")
            head = git(directory, "rev-parse", "HEAD")
        else:
            # Retomar tras una pausa: la integra se revirtió pero el tip sigue siendo
            # ancestro, así que el merge sería un no-op y el contenido quedaría fuera.
            # Se restaura revirtiendo el revierte, por este mismo flujo (LINEA-REVERT).
            objetivo, accion = _aplicado_en_linea(directory, entry["id"])
            if objetivo is not None and accion == "restaurar":
                head = _on_line(ln)
                ticket = entry.get("ticket") or request_id
                try:
                    head = _revertir_commit(directory, objetivo,
                                            f"Reintegra {ticket} ({request_id}) en {ln['branch']}")
                except _ConflictoRevert as exc:
                    _bloqueo_revert(root, entry, ln, exc.archivos, f"reintegra de {request_id}")
                    raise ValueError(f"conflicto al reintegrar {request_id} en {ln['branch']} "
                                     f"({', '.join(exc.archivos) if exc.archivos else 'sin archivos listados'}): "
                                     "revert abortado, línea intacta, PM avisado con [bloqueo]") from exc
        data["linea_integrada"] = head
        inbox.write_request(str(path), data)
        pr = _pr_abierta_de_linea(root, entry["linea"])

    # INTEGRAR-SIN-AUTOBLOQUEO: push y registro corren FUERA del launch_lock.
    # register_pr toma el mismo candado; hacerlo dentro bloqueaba al propio
    # proceso (flock no es reentrante) y corría el gate con el candado tomado.
    # INTEGRAR-REGISTRA: si la línea tiene PR abierta, regístrala sobre la
    # cabeza nueva con el MISMO código que `registrar-pr --linea ... --sha`.
    # El head de la PR es esta cabeza, no el commit de `entregar`.
    # LINEA-PR-CERRADA: una PR de un ciclo anterior (cerrada o mergeada) no
    # es la PR de la línea: se ignora y se integra igual que una línea nueva
    # (el PM abre la PR con registrar-pr --linea). La verificación corre
    # fuera del candado (red: gh, como el push).
    if pr is not None and _pr_sigue_abierta(entry["project"], pr) is False:
        pr = None
    if pr is not None:
        from . import registro as _registro  # tardío: rompe el ciclo lineas<->registro
        git(entry["project"], "push", "origin", ln["branch"])
        _registro.register_pr(root, request_id, pr, head, via_linea=True)
        data = json.loads(path.read_text())
    return data



class _ConflictoRevert(ValueError):
    """El `git revert` en la línea chocó: lleva los archivos en conflicto. El que lo
    captura aborta primero, verifica la línea intacta, avisa al PM y relanza."""

    def __init__(self, archivos: list[str]):
        super().__init__("conflicto al revertir en la línea: "
                         + (", ".join(archivos) if archivos else "sin archivos listados"))
        self.archivos = archivos



def _aplicado_en_linea(line_dir: str, request_id: str) -> tuple[str | None, str]:
    """Estado del pedido en la historia de la línea, desde la cabeza hacia atrás.

    El primer commit propio manda: `Integra`/`Reintegra` ⇒ "sacar" (devuelve ese SHA
    para revertirlo); `Revierte integra` ⇒ "restaurar" (devuelve ese SHA para revertir
    el revierte al retomar); nada propio ⇒ (None, "fuera"). El `(pedido)` entre
    paréntesis desambigua (T-1 no es T-10).
    """
    for row in git(line_dir, "log", "--format=%H %s", "HEAD").splitlines():
        sha, _, subject = row.partition(" ")
        if f"({request_id})" not in subject:
            continue
        if subject.startswith("Revierte integra "):
            return sha, "restaurar"
        if subject.startswith("Integra ") or subject.startswith("Reintegra "):
            return sha, "sacar"
    return None, "fuera"



def _revertir_commit(line_dir: str, objetivo: str, subject: str) -> str:
    """`git revert` del commit con el mensaje dado; devuelve el SHA nuevo.

    Sin reset ni --force: el revert crea un commit nuevo (`--no-edit` + amend solo
    renombra ese commit recién creado). Conflicto ⇒ aborta, verifica la cabeza
    intacta y lanza `_ConflictoRevert`; nunca resuelve a mano.
    """
    head = git(line_dir, "rev-parse", "HEAD")
    partes = git(line_dir, "rev-list", "--parents", "-n", "1", objetivo).split()
    args = ["revert", "--no-edit", objetivo] if len(partes) == 2 else ["revert", "-m", "1", "--no-edit", objetivo]
    done = subprocess.run(["git", "-C", line_dir, *args], capture_output=True, text=True)
    if done.returncode:
        culpables = git(line_dir, "diff", "--name-only", "--diff-filter=U").splitlines()
        subprocess.run(["git", "-C", line_dir, "revert", "--abort"], capture_output=True)
        if git(line_dir, "rev-parse", "HEAD") != head:
            raise ValueError("el abort del revert dejó la línea en un estado distinto; requiere revisión")
        raise _ConflictoRevert(culpables)
    git(line_dir, "commit", "--amend", "-m", subject, "-m", f"Revierte {objetivo}.")
    return git(line_dir, "rev-parse", "HEAD")



def _bloqueo_revert(root: str, entry: dict, ln: dict, archivos: list[str], operacion: str) -> None:
    """Avisa al PM con [bloqueo] qué archivo frenó el revert en su línea."""
    import inbox
    culpables = ", ".join(archivos) if archivos else "sin archivos listados"
    inbox.send(root, entry["pm"], "dev_worktree",
               f"[bloqueo] {operacion} de {entry['id']} en {ln['branch']} en conflicto "
               f"({culpables}): revert abortado, línea intacta. Resuélvelo a mano en "
               f"{ln['directory']} y repite.")



def _revertir_integra(root: str, entry: dict, motivo: str) -> str | None:
    """Chokepoint LINEA-REVERT: saca al pedido de su línea revirtiendo su integra.

    Solo si el pedido tiene línea abierta y su `Integra` está aplicada: `git revert -m 1`
    en el worktree de la línea con mensaje `Revierte integra <ticket> (<pedido>): <motivo>`.
    Si ya estaba revertido (pausa anterior) no toca nada y devuelve ese revierte:
    idempotente. Sin línea, sin línea abierta o sin integra propia ⇒ None, sin tocar nada.
    También es el camino de pausar un pedido en línea (no hay otro); retomar es `integrate`.
    """
    if not entry.get("linea"):
        return None
    path = _line_path(root, entry["linea"])
    if not path.is_file() or json.loads(path.read_text()).get("status") != "open":
        return None
    ln = line(root, entry["linea"])
    directory = ln["directory"]
    _on_line(ln)
    objetivo, accion = _aplicado_en_linea(directory, entry["id"])
    if objetivo is None:
        return None
    if accion == "restaurar":
        return objetivo
    ticket = entry.get("ticket") or entry["id"]
    try:
        return _revertir_commit(directory, objetivo,
                                f"Revierte integra {ticket} ({entry['id']}): {motivo}")
    except _ConflictoRevert as exc:
        _bloqueo_revert(root, entry, ln, exc.archivos, f"revert de Integra {entry['id']}")
        raise ValueError(f"conflicto al revertir Integra {entry['id']} en {ln['branch']} "
                         f"({', '.join(exc.archivos) if exc.archivos else 'sin archivos listados'}): "
                         "revert abortado, línea intacta, PM avisado con [bloqueo]") from exc



def sync_line(root: str, name: str, *, abort_on_conflict: bool = False) -> dict:
    """Trae origin/main a la línea con merge: nunca reescribe los SHA ya integrados.

    Con `abort_on_conflict=True` (lanzamiento automático) el merge conflictivo que
    ESTA sincronización inició se aborta bajo el mismo `launch_lock` en que se
    inició. El manual (`linea sincronizar`) conserva su conducta: deja el merge
    para resolver a mano. Un merge ajeno lo rechaza `_on_line` antes de iniciar
    ningún merge, así que nunca se aborta por el texto de un error.
    """
    import inbox
    proyecto = line(root, name)["project"]
    # GATE-FUERA-CANDADO: la red (fetch) corre fuera del candado; dentro se
    # relee la línea por si cambió entre el fetch y el candado.
    git(proyecto, "fetch", "origin", "main")
    with inbox.launch_lock(root):
        ln = line(root, name)
        _on_line(ln)  # merge ajeno en curso ⇒ propaga, sin abortar nada
        main = git(ln["project"], "rev-parse", "refs/remotes/origin/main")
        directory = ln["directory"]
        head = git(directory, "rev-parse", "HEAD")
        if not _ancestor(ln["project"], main, head):
            done = subprocess.run(["git", "-C", directory, "merge", "--no-ff", "-m",
                                   f"Sincroniza {ln['branch']} con main {main[:12]}", main],
                                  capture_output=True, text=True)
            if done.returncode:
                if not abort_on_conflict:
                    raise ValueError(f"conflicto al sincronizar {ln['branch']} con main: resuélvelo en {directory}, "
                                     "haz git add y git commit, y repite linea sincronizar")
                # Conflicto iniciado por esta sincronización: abortar DENTRO del candado.
                archivos = git(directory, "diff", "--name-only", "--diff-filter=U").splitlines()
                git(directory, "merge", "--abort")
                if git(directory, "rev-parse", "HEAD") != head:
                    raise ValueError(f"conflicto al sincronizar {ln['branch']}; merge abortado pero la línea cambió de SHA")
                detalle = ", ".join(archivos) if archivos else "sin archivos listados"
                raise ValueError(f"conflicto al sincronizar {ln['branch']} con origin/main; merge abortado, "
                                 f"línea intacta ({head[:12]}): {detalle}")
        return {"linea": name, "head": git(directory, "rev-parse", "HEAD"), "main": main}



def close_line(root: str, name: str, integrated_sha: str, db_path: str, synchronize: bool = False) -> dict:
    """Tras el merge del PR de la línea: cierra cada pedido integrado y retira la línea.

    M-154: sin suites (el gate único corrió en registrar-pr). Todas las
    validaciones baratas (SHA, estado) van antes de cualquier trabajo
    (sincronizar, retirar). --integrado acepta cualquier SHA de main que
    contenga el merge, no solo el tip exacto.
    """
    import inbox
    from . import cierre as _cierre  # tardío: rompe el ciclo lineas<->cierre
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe")
    ln = json.loads(path.read_text())
    if ln.get("status") == "closed":
        return ln
    project = ln["project"]
    sha = _commit(project, integrated_sha)
    branch_ref = f"refs/heads/{ln['branch']}"
    local = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref], capture_output=True, text=True)
    head = local.stdout.strip() if local.returncode == 0 else None
    if head and not _ancestor(project, head, sha):
        raise ValueError(f"{ln['branch']} no está contenida en {sha[:12]} por ascendencia: mergea su PR con "
                         "merge commit (no squash ni rebase) y repite")
    if synchronize:
        _traer_main(project)
    if not _ancestor(project, sha, git(project, "rev-parse", "refs/heads/main")):
        raise ValueError(f"--integrado {sha[:12]} no está en main: usa un SHA de main que contenga "
                         "el merge (el tip actual o un ancestro posterior al merge) y repite el cierre")
    pending = _line_requests(root, name)
    closed = [_cierre.close(root, d["id"], sha, db_path)["id"] for d in pending if d.get("linea_integrada")]
    left = [d["id"] for d in pending if not d.get("linea_integrada")]
    with inbox.launch_lock(root):
        directory = ln["directory"]
        if Path(directory).exists():
            if _on_line(ln) != head:
                raise ValueError("la línea avanzó durante el cierre")
            git(project, "worktree", "unlock", directory)
            git(project, "worktree", "remove", directory)
        if head:
            subprocess.run(["git", "-C", project, "update-ref", "-d", branch_ref, head], check=True)
        motivo = _borrar_rama_remota(project, ln["branch"])
        ln.update(status="closed", closed=sha, cerrados=closed, sin_integrar=left)
        if motivo:
            ln["rama-remota"] = motivo
        inbox.write_request(str(path), ln)
        return ln


def prune_closed_remote_branches(root: str) -> dict:
    """Borra ramas remotas integradas de líneas closed; nunca examina otras."""
    import inbox
    borradas, conservadas = [], []
    for path in sorted((Path(root) / ".lineas").glob("*.json")):
        try:
            ln = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        if ln.get("status") != "closed":
            continue
        motivo = _borrar_rama_remota(ln["project"], ln["branch"])
        if motivo:
            ln["rama-remota"] = motivo
            conservadas.append(ln["linea"])
        else:
            ln.pop("rama-remota", None)
            borradas.append(ln["linea"])
        inbox.write_request(str(path), ln)
    return {"borradas": borradas, "conservadas": conservadas}


def discard_line(root: str, name: str, reason: str) -> dict:
    """Archiva una línea sin merge: cierra su PR, conserva la rama remota y libera su nombre."""
    import inbox
    import pr_watch
    from datetime import datetime
    if not reason or not reason.strip():
        raise ValueError("linea descartar exige --motivo no vacío")
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe")
    ln = json.loads(path.read_text())
    if ln.get("status") == "discarded":
        return ln
    if ln.get("status") != "open":
        raise ValueError(f"la línea {name} no está abierta")
    pending = _line_requests(root, name)
    integrated = [d for d in pending if d.get("linea_integrada")]
    _on_line(ln)
    pr = _pr_de_linea(root, name)
    project, branch = ln["project"], ln["branch"]
    head = git(project, "rev-parse", f"refs/heads/{branch}")
    origin_url = git(project, "config", "--get", "remote.origin.url")
    name_with_owner = pr_watch._origin_name(origin_url)
    remote_url = subprocess.run(["git", "-C", project, "config", "--get", "remote.origin.pushurl"],
                                 capture_output=True, text=True)
    remote_url = remote_url.stdout.strip() if remote_url.returncode == 0 else origin_url
    archived = f"archive/{branch}-{head[:8]}"
    local_archive = f"refs/heads/{archived}"
    existing = subprocess.run(["git", "-C", project, "rev-parse", "-q", "--verify", local_archive],
                              capture_output=True, text=True)
    if existing.returncode == 0 and existing.stdout.strip() != head:
        raise ValueError(f"el ref de archivo {archived} ya existe con otro SHA; línea conservada")
    if existing.returncode != 0:
        git(project, "update-ref", local_archive, head)

    # GitHub's ref API cannot upload objects. Push both durable refs atomically,
    # then verify them before closing the PR or removing the local line.
    def remote_sha(ref: str) -> str | None:
        result = subprocess.run(["git", "-C", project, "ls-remote", remote_url, f"refs/heads/{ref}"],
                                capture_output=True, text=True)
        if result.returncode:
            raise ValueError(f"no se pudo verificar el ref remoto {ref}: {result.stderr.strip()}")
        rows = result.stdout.splitlines()
        if not rows:
            return None
        fields = rows[0].split()
        if len(fields) != 2 or fields[1] != f"refs/heads/{ref}" or not re.fullmatch(r"[0-9a-f]{40}", fields[0]):
            raise ValueError(f"origin devolvió un ref inválido para {ref}")
        return fields[0]

    original_sha = remote_sha(branch)
    archived_sha = remote_sha(archived)
    remote_archive = f"archive/{branch}-remote-{original_sha[:8]}" if original_sha and original_sha != head else archived
    remote_archive_sha = remote_sha(remote_archive) if remote_archive != archived else archived_sha
    if archived_sha is not None and archived_sha != head:
        raise ValueError(f"el ref remoto de archivo {archived} tiene otro SHA; línea conservada")
    if remote_archive_sha is not None and original_sha and remote_archive_sha != original_sha:
        raise ValueError(f"el ref remoto de archivo {remote_archive} tiene otro SHA; línea conservada")
    if original_sha is not None:
        fetch_ref = f"refs/linea-descartar-temporal/{branch.replace('/', '-')}-{head[:8]}"
        try:
            fetched = subprocess.run(["git", "-C", project, "fetch", remote_url, f"refs/heads/{branch}:{fetch_ref}"], capture_output=True, text=True)
            if fetched.returncode:
                raise ValueError(f"no se pudo traer el historial remoto de {branch}: {fetched.stderr.strip()}")
            fetched_sha = git(project, "rev-parse", fetch_ref)
            if fetched_sha != original_sha:
                raise ValueError(f"la rama remota {branch} cambió durante fetch: observado {original_sha}, fetch {fetched_sha}")
            refs = [f"{head}:refs/heads/{archived}"]
            if original_sha != head:
                refs.append(f"{fetch_ref}:refs/heads/{remote_archive}")
            refs.append(f":refs/heads/{branch}")
            pushed = subprocess.run(["git", "-C", project, "push", "--atomic",
                                     f"--force-with-lease=refs/heads/{branch}:{fetched_sha}",
                                     remote_url, *refs], capture_output=True, text=True)
            if pushed.returncode:
                raise ValueError(f"no se pudo archivar el historial remoto: {pushed.stderr.strip()}")
        finally:
            subprocess.run(["git", "-C", project, "update-ref", "-d", fetch_ref], capture_output=True)
        if remote_sha(archived) != head or (original_sha != head and remote_sha(remote_archive) != original_sha) or remote_sha(branch) is not None:
            raise ValueError(f"el archivo remoto no conserva ambos historiales de {branch}; línea conservada")
    elif archived_sha is None:
        # No remote ref: a newly opened line has no unique commits; an offline
        # local line is retained by the durable local archive ref above.
        unique = git(project, "rev-list", "--count", f"refs/heads/main..{head}")
        if int(unique) == 0:
            git(project, "update-ref", "-d", local_archive, head)
            archived = None
    if pr is not None:
        details = json.loads(pr_watch._gh(project, "api", f"repos/{name_with_owner}/pulls/{pr}"))
        if details.get("state") == "open" and details.get("merged") is not True:
            pr_watch._gh(project, "pr", "close", str(pr))
    with inbox.launch_lock(root):
        current = json.loads(path.read_text())
        if current.get("status") != "open" or git(project, "rev-parse", f"refs/heads/{branch}") != head:
            raise ValueError("la línea cambió durante el descarte; no se retiró localmente")
        for delivery in integrated:
            receipt_path = receipt(root, delivery["id"])
            data = json.loads(receipt_path.read_text())
            if data.get("status") == "delivered":
                for key in ("linea_integrada", "pr", "pr_head", "preview"):
                    data.pop(key, None)
                inbox.write_request(str(receipt_path), data)
        if archived is not None and git(project, "rev-parse", local_archive) != head:
            raise ValueError("el ref local de archivo cambió durante el descarte; línea conservada")
        git(project, "worktree", "unlock", ln["directory"])
        git(project, "worktree", "remove", "--force", ln["directory"])
        git(project, "update-ref", "-d", f"refs/heads/{branch}", head)
        ln.update(status="discarded", motivo=reason.strip(),
                  fecha=datetime.now().astimezone().isoformat(timespec="seconds"),
                  archivada=archived, archivo_sha=head if archived else None,
                  devueltos=[d["id"] for d in integrated])
        inbox.write_request(str(path), ln)
        return ln
