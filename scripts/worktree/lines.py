#!/usr/bin/env python3
"""Ramas de integración del PM (abrir, integrar, sincronizar, cerrar)."""
from __future__ import annotations

from core import main as refmain
from pathlib import Path
from worktree import branch_guard
import json
import os
import re
import subprocess
from urllib.parse import quote
from core import receipt_contract as _contrato
from worktree import integrable as integrable; from worktree import state as nucleo
from core.records import TOPE_LINEA, line_requests  # CORTE-CAPAS-BOARD: capa 0
from worktree.state import CAMPOS_MARKER, FINAL, MARKER, _ancestor, _binding, _clean, _commit, _entry, _gitdir, _idle, _estado, _line_path, _main_fresco, _traer_main, git, line, metadata, receipt, recibos as leer_recibos, unlock_tolerante
from messaging.store import escribir_estado, proyectar_recibo

# TOPE_LINEA y `line_requests` se reexportan desde core.records (CORTE-CAPAS-BOARD).


def _borrar_rama_remota(project: str, rama: str) -> str | None:
    """Borra origin/<rama> solo cuando su tip está contenido en origin/main."""
    ref = f"refs/remotes/origin/{rama}"
    if subprocess.run(["git", "-C", project, "rev-parse", "--verify", ref], capture_output=True).returncode:
        return None
    remota_sha = git(project, "rev-parse", ref)
    try:
        integrada = _ancestor(project, remota_sha, git(project, "rev-parse", refmain.REF))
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


def _pr_de_linea(root: str, name: str) -> int | None:
    """PR que congela la línea: la de algún pedido pendiente de ella (T-CONGELA)."""
    prs = sorted(d["pr"] for d in line_requests(root, name)
                 if isinstance(d.get("pr"), int) and not isinstance(d.get("pr"), bool))
    return prs[0] if prs else None


def _registro_activo(root: str, nombre: str) -> bool:
    """¿El registro `.lineas/<nombre>.json` existe y su línea sigue activa? Fail-closed: False."""
    import messaging.mailbox as inbox
    registro = _line_path(root, nombre)
    try:
        return registro.is_file() and inbox.linea_activa(json.loads(registro.read_text()))
    except (OSError, ValueError):
        return False


def quieto_en_linea(root: str, ticket: str) -> str:
    """Ticket quieto en línea con PR: línea, PR y cómo sacarlo; '' si no hay."""
    import shlex
    for _pid, data, _ in leer_recibos(root):
        if data.get("ticket") != ticket or data.get("status") != "delivered":
            continue
        linea = data.get("linea")
        pedido = data.get("id")
        if not linea or not pedido or not data.get("linea_integrada"):
            continue
        if not _registro_activo(root, linea):
            continue
        pr = _pr_de_linea(root, linea)  # la PR que congela la línea
        if pr is None:
            continue
        otros = [dato.get("ticket") or dato.get("id")
                 for _pid, dato, _ in leer_recibos(root)
                 if (dato.get("pr") == pr and dato.get("status") == "delivered"
                     and dato.get("id") != pedido)]
        motivo = f"quieto en línea {linea} con PR #{pr}"
        cmd = (f"{_contrato.INTERPRETE} {shlex.quote(_contrato.HERRAMIENTA)} descartar {shlex.quote(root)} "
               f"--pedido {shlex.quote(pedido)} --motivo {shlex.quote(motivo)}")
        return (" — " + f"en línea {linea}, PR #{pr} abierta"
                + (f", compartida con {', '.join(otros)}" if otros else "")
                + f"; sácalo en un paso: {cmd} (vía descartar, llega a _revertir_integra)")
    return ""


def _pr_abierta_de_linea(root: str, name: str) -> int | None:
    """PR de la línea: la registrada en cualquier recibo de ella, o None."""
    recientes = [(path.stat().st_mtime, data["pr"])
                 for _pid, data, path in leer_recibos(root)
                 if data.get("linea") == name and isinstance(data.get("pr"), int)
                 and not isinstance(data.get("pr"), bool)]
    return max(recientes)[1] if recientes else None


def _pr_sigue_abierta(project: str, pr: int) -> bool | None:
    """True si la PR sigue abierta; False si cerró; None si no verificable."""
    import worktree.pr_watch as pr_watch
    try:
        pr_watch.pull_identity(project, pr, require_open=True)
    except ValueError as exc:
        if "ya no está abierto" in str(exc):  # pr_watch.pull_identity: cerrada/mergeada
            return False
        return None
    return True


def _estado_fila(entry: dict) -> str:
    """La fila del ticket en STATUS: una sola lectura, la de `_corrige_devuelto`."""
    import core.config as gestion
    import board.status as status
    ticket = entry.get("ticket") or status.ticket_de_pedido(entry.get("id") or "")
    if not entry.get("gestion") or not ticket:
        return ""
    try:
        filas = status._filas(gestion.raiz_gestion(entry["gestion"]), ticket)
    except (OSError, ValueError):
        return ""
    if len(filas) != 1:
        return ""
    celda = filas[0][2][3].strip()
    return status.estado_de(celda) or (w if (w := celda.split()[0]) in nucleo.SIN_ENTREGA else "")


def _corrige_devuelto(entry: dict) -> bool:
    """True si el pedido corrige un ticket devuelto (fila `returned`)."""
    return _estado_fila(entry) == "returned"


def terminal_ticket(entry: dict) -> bool:
    """La verdad del ticket manda: una fila terminal nunca se integra sola."""
    return _estado_fila(entry) in nucleo.FINAL


def _on_line(ln: dict) -> str:
    """Valida rama + directorio del worktree de la línea y devuelve su HEAD."""
    directory = ln["directory"]
    meta = metadata(directory)
    if meta is None or meta.get("branch") != ln["branch"]:
        raise ValueError("metadata de la línea no coincide")
    if git(directory, "symbolic-ref", "HEAD") != f"refs/heads/{ln['branch']}":
        raise ValueError(f"el worktree de la línea no está en {ln['branch']}")
    if subprocess.run(["git", "-C", directory, "rev-parse", "-q", "--verify", "MERGE_HEAD"],
                      capture_output=True).returncode == 0:
        raise ValueError(f"merge en curso en {directory}: resuelve, haz git add y git commit, y repite")
    _clean(directory)
    return git(directory, "rev-parse", "HEAD")


def pm_line(root: str, pm: str, project: str) -> str:
    """Una línea por PM: reutiliza su línea activa en ese proyecto o abre una."""
    import messaging.mailbox as inbox
    project = os.path.realpath(project)
    mine = [ln["linea"] for ln in inbox._lineas_abiertas(root)
            if ln.get("pm") == pm and os.path.realpath(ln.get("project", "")) == project]
    if len(mine) > 1:
        raise ValueError(f"{pm} tiene varias líneas abiertas ({', '.join(mine)}); indica --linea")
    if mine:
        # LINEA-CIERRE-LIMPIO punto 4: lanzar sobre una línea vieja exige que
        # no arrastre commits de tickets dropped o closed fuera de main.
        from worktree.state import lanzar_modulo
        _lanzar = lanzar_modulo()  # tardío: lanzar importa dev_worktree
        _lanzar.exigir_linea_para_lanzar(root, mine[0])
        return mine[0]
    return open_line(root, re.sub(r"^pm-", "", pm.lower()), pm, project)["linea"]


def open_line(root: str, name: str, pm: str, project: str) -> dict:
    import messaging.mailbox as inbox
    project = _binding(root, project)
    # GATE-FUERA-CANDADO: la red (fetch de origin/main) corre fuera del candado;
    # retenerlo aquí frenaba lanzamientos y cierres.
    base = _main_fresco(project)
    with inbox.launch_lock(root):
        path = _line_path(root, name)
        if path.is_file():
            current = json.loads(path.read_text())
            if inbox.linea_activa(current):
                if current["pm"] != pm or current["project"] != project:
                    raise ValueError(f"la línea {name} ya es de {current['pm']}")
                return current
        # 2026-11-18: el PO creyó que «solo puede adoptar sesiones» y le pidió al dueño abrir un PM.
        # Toda línea nueva pasa por aquí (también la que abre lanzar sin --linea): un PM sin sesión
        # registrada se frena con el comando que la crea, en el momento en que hace falta.
        import wakeup.sessions as pm_sessions
        from core import turn
        if pm not in pm_sessions.registry(root):
            alta = turn.cita_para(project, "wake", "--pm", root, pm, "--repo", project)  # P10
            raise ValueError(
                f"{pm} no tiene sesión registrada en {Path(root, pm_sessions.REGISTRY)}. Créala tú, "
                f"no se le pide al dueño: {alta}")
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
        valores = {"id": f"linea-{name}", "linea": name, "pm": pm, "project": project,
                   "branch": branch, "base": base,
                   "gestion": str(Path(root).resolve().parent), "directory": directory}
        data = {key: valores[key] for key in CAMPOS_MARKER}
        data.update(linea=name, pm=pm)
        gd = _gitdir(directory)
        assert gd is not None
        (gd / MARKER).write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
        _estado(project, directory)
        path.parent.mkdir(exist_ok=True)
        escribir_estado(str(path), data)
        return data


def destino(root: str, nombre: str) -> dict | None:
    """La línea tiene worktree vivo: existe, no está retirada y su directorio está."""
    try: ln = line(root, nombre)
    except ValueError: return None
    estado = ln.get("status")
    directorio = ln.get("directory") or ""
    return None if estado in ("closed", "discarded") or not os.path.isdir(directorio) else ln


def integrate(root: str, request_id: str, db_path: str) -> dict:
    """El PM integra una entrega verificada a su línea con merge --no-ff, en el worktree de la línea."""
    import messaging.mailbox as inbox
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
        integrable.exigir(root, entry, data)
        if not entry.get("linea"):
            raise ValueError("el pedido no se lanzó en una línea; sigue el flujo de un PR por pedido")
        ln = destino(root, entry["linea"])
        if ln is None:
            raise ValueError(f"la línea {entry['linea']} ya no tiene worktree: no se integra")
        _idle(root, entry)
        congelado = _pr_de_linea(root, entry["linea"])
        if congelado is not None and not _corrige_devuelto(entry):
            raise ValueError(
                f"la línea {ln['linea']} está congelada por el PR #{congelado} registrado: "
                f"no se integra hasta el merge o la cancelación del PR (ver `dev_worktree.py "
                f"cerrar {root} --linea {ln['linea']} --integrado <SHA>` tras el merge)")
    # TRANSICION-UNICA: el merge (largo) corre fuera del candado; el único
    # escritor relee y valida al final. INTEGRAR-SIN-AUTOBLOQUEO: push y
    # registro también corren fuera del launch_lock.
    tip = _commit(entry["project"], data["commit"])
    directory = ln["directory"]
    head = git(directory, "rev-parse", "HEAD")
    if not _ancestor(entry["project"], tip, head):
        head = _on_line(ln)
        busy = [d["id"] for d in line_requests(root, ln["linea"]) if d.get("linea_integrada")]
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
    campos = {k: v for k, v in data.items() if k not in ("id", "status", "linea_integrada")}
    proyectar_recibo(root, request_id, _esperado=data, linea_integrada=head, **campos)
    data = dict(data, linea_integrada=head)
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
        from worktree import register as _registro  # tardío: rompe el ciclo lineas<->registro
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
    """(SHA, acción) del primer commit propio del pedido, desde la cabeza."""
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
    """`git revert` del commit; conflicto ⇒ aborta y lanza `_ConflictoRevert`."""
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
    import messaging.routing as ruteo
    culpables = ", ".join(archivos) if archivos else "sin archivos listados"
    ruteo.enviar(root, "tecnico", "dev_worktree",
                 f"[bloqueo] {operacion} de {entry['id']} en {ln['branch']} en conflicto "
                 f"({culpables}): revert abortado, línea intacta. Resuélvelo a mano en "
                 f"{ln['directory']} y repite.", pm=entry["pm"])


def revertir_integra(root: str, entry: dict, motivo: str) -> str | None:
    """Chokepoint LINEA-REVERT: revierte la `Integra` del pedido en su línea.

    Idempotente; sin línea activa o sin integra propia ⇒ None.
    """
    import messaging.mailbox as inbox
    if not entry.get("linea"):
        return None
    path = _line_path(root, entry["linea"])
    if not path.is_file() or not inbox.linea_activa(json.loads(path.read_text())):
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
    """Trae origin/main a la línea con merge, sin reescribir SHA integrados."""
    import messaging.mailbox as inbox
    proyecto = line(root, name)["project"]
    # GATE-FUERA-CANDADO: la red (fetch) corre fuera del candado; dentro se
    # relee la línea por si cambió entre el fetch y el candado.
    git(proyecto, "fetch", "origin", refmain.NOMBRE)
    with inbox.launch_lock(root):
        ln = line(root, name)
        _on_line(ln)  # merge ajeno en curso ⇒ propaga, sin abortar nada
        main = git(ln["project"], "rev-parse", refmain.REF)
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
        return {"linea": name, "head": git(directory, "rev-parse", "HEAD"), refmain.NOMBRE: main}


def _retirar_linea(root: str, ln: dict, estado: dict, *, forzado: bool,
                   head: str | None = None) -> dict:
    """Retiro físico común: worktree, rama local y remota; tip en `sha_final`.

    Idempotente; con `head` detecta avances concurrentes. Asume `launch_lock`.
    """
    import messaging.mailbox as inbox
    project, directory, branch = ln["project"], ln["directory"], ln["branch"]
    if Path(directory).exists():
        unlock_tolerante(project, directory)
        git(project, "worktree", "remove", directory, *(["--force"] if forzado else []))
    ref = f"refs/heads/{branch}"
    presente = subprocess.run(["git", "-C", project, "rev-parse", "--verify", ref],
                              capture_output=True, text=True)
    sha_final = presente.stdout.strip() if presente.returncode == 0 else None
    if sha_final is not None:
        if head is not None and sha_final != head:
            raise ValueError("la rama avanzó durante el retiro")
        branch_guard.delete_branch_if_free(project, ref, sha_final, excluir=directory, git=git)
    elif head is not None:
        sha_final = head
    remoto = subprocess.run(
        ["git", "-C", project, "rev-parse", "--verify", f"refs/remotes/origin/{branch}"],
        capture_output=True, text=True)
    sha_remoto = remoto.stdout.strip() if remoto.returncode == 0 else None
    motivo = _borrar_rama_remota(project, branch)
    ln.update(estado)
    if sha_final is not None:
        ln["sha_final"] = sha_final
    if sha_remoto is not None and sha_remoto != sha_final:
        ln["sha_remoto"] = sha_remoto
    else:
        ln.pop("sha_remoto", None)
    if motivo:
        ln["rama-remota"] = motivo
    else:
        ln.pop("rama-remota", None)
    escribir_estado(str(_line_path(root, ln["linea"])), ln)
    return ln


def _vivos_tras_head(root: str, name: str, project: str, pr_head: str | None) -> list[str]:
    """Pedidos vivos cuyo trabajo no está en el head de la PR mergeada."""
    if not pr_head:
        return []
    import worktree.pr_watch as pr_watch
    vivos = pr_watch.pedidos_vivos_por_linea(root).get(name, [])
    if not vivos:
        return []
    por_id = {d.get("id"): d for d in line_requests(root, name)}
    tras = []
    for entry in vivos:
        pid = entry.get("id")
        if not pid:
            continue
        recibo = por_id.get(pid, entry)
        integrada = recibo.get("linea_integrada")
        if integrada and _ancestor(project, integrada, pr_head):
            continue  # integrado en la PR: se cierra con ella
        tras.append(pid)
    return tras


def _integrado_en(project: str, commit: str, sha: str) -> bool:
    """CIERRE-LINEA-POSTMERGE: ascendencia o árbol idéntico al del merge.

    Un sync posterior al merge deja la punta fuera por ascendencia pero con el
    mismo contenido; eso también es integración y no debe abortar el cierre.
    Solo vale si `--integrado` es un merge commit: un squash también deja el
    árbol idéntico y sigue rechazándose (candado `test_squash_de_la_linea`).
    """
    if _ancestor(project, commit, sha):
        return True
    if len(git(project, "rev-list", "--parents", "-n", "1", sha).split()) <= 2:
        return False
    return (git(project, "rev-parse", f"{commit}^{{tree}}")
            == git(project, "rev-parse", f"{sha}^{{tree}}"))


def close_line(root: str, name: str, integrated_sha: str, db_path: str, synchronize: bool = False,
               *, pr_head: str | None = None) -> dict:
    """Cierra lo que la PR integró y retira la rama si su punta está en main.

    Con el `pr_head` del recibo decide qué pedidos cierra (M-154: sin suites).
    """
    import messaging.mailbox as inbox
    from worktree import close as _cierre  # tardío: rompe el ciclo lineas<->cierre
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe")
    ln = json.loads(path.read_text())
    project = ln["project"]
    sha = _commit(project, integrated_sha)
    pending = line_requests(root, name)
    pr_head = pr_head or next((d["pr_head"] for d in pending if d.get("pr_head")), None)
    branch_ref = f"refs/heads/{ln['branch']}"
    local = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref], capture_output=True, text=True)
    head = local.stdout.strip() if local.returncode == 0 else None
    # CIERRE-LINEA-POSTMERGE: la integración se comprueba ANTES de sincronizar.
    if not pr_head and head and not _integrado_en(project, head, sha):
        raise ValueError(f"{ln['branch']} no está contenida en {sha[:12]} por ascendencia: mergea su PR con "
                         "merge commit (no squash ni rebase) y repite")
    if pr_head and not _integrado_en(project, pr_head, sha):
        raise ValueError(f"el head de la PR {pr_head[:12]} no está en ese SHA ({sha[:12]}): mergea con merge commit y repite")
    aviso = _cierre._traer_main_con_aviso(project) if synchronize else None

    def _con_aviso(dato: dict) -> dict:
        return dict(dato, **{"sin-sincronizar": aviso}) if aviso else dato

    if not _cierre._en_main(project, sha):
        raise ValueError(f"--integrado {sha[:12]} no está en main: usa un SHA de main que contenga "
                         "el merge (el tip actual o un ancestro posterior al merge) y repite el cierre")
    vivos_tras = _vivos_tras_head(root, name, project, pr_head)

    def en_pr(dato: dict) -> bool:
        """Lo que la PR integró: sin head registrado se cierra todo como siempre."""
        if not pr_head:
            return True
        integrada = dato.get("linea_integrada")
        return bool(integrada) and _ancestor(project, integrada, pr_head)

    # CIERRE-LINEA-POSTMERGE: se decide el retiro ANTES de tocar los recibos.
    # Si la línea no se retira se conservan, y si el retiro no puede hacerse se
    # falla aquí: ningún recibo queda cerrado sin haber retirado la línea.
    sin_retiro = bool(vivos_tras) or bool(head and not _ancestor(project, head, sha))
    if not sin_retiro:
        directory = ln["directory"]
        if Path(directory).exists() and _on_line(ln) != head:
            raise ValueError("la línea avanzó durante el cierre")
    closed = [_cierre.close(root, d["id"], sha, db_path)["id"]
              for d in pending if en_pr(d) and d.get("id") not in vivos_tras]
    left = [d["id"] for d in pending if not en_pr(d) or d.get("id") in vivos_tras]
    if sin_retiro:
        # Decisión «A»: con vivos o con la punta fuera de main no se retira una
        # rama con trabajo; la línea sigue abierta con cerrados/sin_integrar.
        with inbox.launch_lock(root):
            actual = json.loads(path.read_text())
            actual.update(cerrados=closed, sin_integrar=left, vivos=vivos_tras)
            escribir_estado(str(path), actual)
        return _con_aviso(dict(actual, cerrados=closed, sin_integrar=left, vivos=vivos_tras))
    with inbox.launch_lock(root):
        return _con_aviso(_retirar_linea(
            root, ln, {"closed": sha, "cerrados": closed, "sin_integrar": left},
            forzado=False, head=head))


def prune_closed_remote_branches(root: str, linea: str | None = None) -> dict:
    """Borra ramas remotas integradas; `_borrar_rama_remota` decide por git."""
    borradas, conservadas = [], []
    for path in sorted((Path(root) / ".lineas").glob(f"{linea or '*'}.json")):
        try:
            ln = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        motivo = _borrar_rama_remota(ln["project"], ln["branch"])
        if motivo:
            ln["rama-remota"] = motivo
            conservadas.append(ln["linea"])
        else:
            ln.pop("rama-remota", None)
            borradas.append(ln["linea"])
        escribir_estado(str(path), ln)
    return {"borradas": borradas, "conservadas": conservadas}


def discard_line(root: str, name: str, reason: str) -> dict:
    """Retira la línea sin merge: borra rama, cierra PR y libera su nombre.

    Un solo retiro (LINEA-CIERRE-LIMPIO 1 y 5): salta lo que ya se retiró. Borra,
    no archiva: el tip queda en `sha_final` (y en `sha_remoto` si difería).
    """
    import messaging.mailbox as inbox
    import worktree.pr_watch as pr_watch
    from datetime import datetime
    if not reason or not reason.strip():
        raise ValueError("linea descartar exige --motivo no vacío")
    path = _line_path(root, name)
    if not path.is_file():
        raise ValueError(f"la línea {name} no existe")
    ln = json.loads(path.read_text())
    pending = line_requests(root, name)
    integrated = [d for d in pending if d.get("linea_integrada")]
    if Path(ln["directory"]).exists():
        _on_line(ln)  # identidad (rama + directorio) y limpieza; la base no se compara
    pr = _pr_de_linea(root, name)
    project, branch = ln["project"], ln["branch"]
    presente = subprocess.run(["git", "-C", project, "rev-parse", "--verify", f"refs/heads/{branch}"],
                              capture_output=True, text=True)
    head = presente.stdout.strip() if presente.returncode == 0 else None
    if pr is not None:
        origin_url = git(project, "config", "--get", "remote.origin.url")
        name_with_owner = pr_watch.origin_name(origin_url)
        details = json.loads(pr_watch.gh(project, "api", f"repos/{name_with_owner}/pulls/{pr}"))
        if details.get("state") == "open" and details.get("merged") is not True:
            pr_watch.gh(project, "pr", "close", str(pr))
    with inbox.launch_lock(root):
        current = json.loads(path.read_text())  # relectura bajo candado
        if head is not None:
            actual = subprocess.run(["git", "-C", project, "rev-parse", "--verify", f"refs/heads/{branch}"],
                                    capture_output=True, text=True)
            if actual.returncode != 0 or actual.stdout.strip() != head:
                raise ValueError("la línea cambió durante el descarte; no se retiró localmente")
        # Los recibos devueltos se escriben después: proyectar_recibo toma el mismo
        # candado, así que llamarlo aquí lo anidaría.
        devueltos = [d["id"] for d in integrated]
        resultado = _retirar_linea(
            root, ln, {"motivo": reason.strip(),
                       "fecha": datetime.now().astimezone().isoformat(timespec="seconds"),
                       "devueltos": devueltos},
            forzado=True, head=head)
    from worktree import batch as _lote  # LOTE-CHICOS: sacar uno no devuelve el lote entero
    for pid in devueltos:
        data = json.loads(receipt(root, pid).read_text())
        if data.get("status") == "delivered":
            nota = _lote.nota_salida(root, pid, reason) if _lote.es_linea_lote(name) else ""
            proyectar_recibo(root, pid, _quitar=("linea_integrada", "pr", "pr_head", "preview"),
                         **({"lote_salida": nota} if nota else {}))
    return resultado


def retirar_si_huerfana(root: str, entry: dict, resultado: dict) -> dict:
    """LINEA-HUERFANA: retira la línea al quedar sin pedidos vivos ni PR abierta."""
    nombre = entry.get("linea")
    if not nombre:
        return resultado
    import worktree.pr_watch as pr_watch
    abierta = _registro_activo(root, nombre)
    vivos = pr_watch.pedidos_vivos_por_linea(root).get(nombre)
    pr = _pr_abierta_de_linea(root, nombre)
    if (abierta and not vivos
            and (pr is None or _pr_sigue_abierta(entry["project"], pr) is False)):
        discard_line(root, nombre, "sin pedidos vivos")
    return resultado
