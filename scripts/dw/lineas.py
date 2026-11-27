#!/usr/bin/env python3
"""Ramas de integración del PM (abrir, integrar, sincronizar, cerrar)."""
from __future__ import annotations

from pathlib import Path
import json
import os
import re
import subprocess
from urllib.parse import quote
from .nucleo import FINAL, MARKER, _ancestor, _binding, _clean, _commit, _entry, _gitdir, _idle, _line_path, _link_modules, _main_fresco, _traer_main, git, line, metadata, receipt, recibos as leer_recibos
from .transicion import escribir_estado, transicionar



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
    return [data for _pid, data, _ in leer_recibos(root)
            if data.get("linea") == name and data.get("status") not in FINAL]



def _pr_de_linea(root: str, name: str) -> int | None:
    """PR que congela la línea: el registrado en algún pedido pendiente de ella (T-CONGELA).

    Barato: solo lee los recibos (.delivery), sin red. La línea se descongela
    sola con el merge o el cierre (el pedido sale de `_line_requests`).
    """
    prs = sorted(d["pr"] for d in _line_requests(root, name)
                 if isinstance(d.get("pr"), int) and not isinstance(d.get("pr"), bool))
    return prs[0] if prs else None


def _pr_head_de_linea(root: str, name: str) -> str | None:
    """Head de la PR registrado en los recibos pendientes de la línea.

    La fuente es una sola (el recibo): `mergear --pr` y `cerrar --linea` deciden
    con el mismo dato, aunque la punta haya avanzado por syncs posteriores.
    """
    heads = [d["pr_head"] for d in _line_requests(root, name) if d.get("pr_head")]
    return heads[0] if heads else None



def quieto_en_linea(root: str, ticket: str) -> str:
    """Sufijo para el aviso de ticket quieto integrado en una línea con PR abierta.

    Nombra la línea, la PR, los otros pedidos que comparten esa PR y el comando
    de un paso para sacar el pedido de la línea: `descartar --pedido`, que llega
    a `_revertir_integra` (LINEA-REVERT). Devuelve '' si el ticket no tiene una
    entrega integrada en una línea abierta con PR: el aviso queda como hoy.
    Barato: solo recibos y registros en disco, sin git ni red.
    """
    import shlex
    for _pid, data, _ in leer_recibos(root):
        if data.get("ticket") != ticket or data.get("status") != "delivered":
            continue
        linea = data.get("linea")
        pedido = data.get("id")
        if not linea or not pedido or not data.get("linea_integrada"):
            continue
        registro = _line_path(root, linea)
        try:
            abierta = registro.is_file() and json.loads(registro.read_text()).get("status") == "open"
        except (OSError, ValueError):
            abierta = False
        if not abierta:
            continue
        pr = _pr_de_linea(root, linea)  # la PR que congela la línea
        if pr is None:
            continue
        otros = [dato.get("ticket") or dato.get("id")
                 for _pid, dato, _ in leer_recibos(root)
                 if (dato.get("pr") == pr and dato.get("status") == "delivered"
                     and dato.get("id") != pedido)]
        script = Path(__file__).resolve().parent.parent / "dev_worktree.py"
        motivo = f"quieto en línea {linea} con PR #{pr}"
        cmd = (f"python3 {shlex.quote(str(script))} descartar {shlex.quote(root)} "
               f"--pedido {shlex.quote(pedido)} --motivo {shlex.quote(motivo)}")
        return (" — " + f"en línea {linea}, PR #{pr} abierta"
                + (f", compartida con {', '.join(otros)}" if otros else "")
                + f"; sácalo en un paso: {cmd} (vía descartar, llega a _revertir_integra)")
    return ""


def _pr_abierta_de_linea(root: str, name: str) -> int | None:
    """PR de la línea: la registrada en cualquier recibo de ella, o None.

    Barato y sin red: el recibo de la entrega anterior puede estar
    cerrado/descartado (rework de otro pedido de la línea) y ya no aparecer en
    `_line_requests`, pero su `pr` sigue en disco. Si ningún recibo de la línea
    registró PR, no hay PR que re-registrar y el recibo queda como hoy.
    """
    recientes = [(path.stat().st_mtime, data["pr"])
                 for _pid, data, path in leer_recibos(root)
                 if data.get("linea") == name and isinstance(data.get("pr"), int)
                 and not isinstance(data.get("pr"), bool)]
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
    """Valida el worktree de la línea y devuelve su HEAD.

    La identidad de la línea es rama + directorio del registro
    (LINEA-CIERRE-LIMPIO punto 2): la base cambia con cada sincronización y
    no se compara. El directorio lo impone `metadata` (falla si el marcador
    apunta a otro lado); aquí solo se exige la rama.
    """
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
        # LINEA-CIERRE-LIMPIO punto 4: lanzar sobre una línea vieja exige que
        # no arrastre commits de tickets dropped o closed fuera de main.
        import lanzar as _lanzar  # tardío: lanzar importa dev_worktree
        _lanzar.exigir_linea_para_lanzar(root, mine[0])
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
        escribir_estado(str(path), dict(data, status="open"))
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
    # TRANSICION-UNICA: el merge (largo) corre fuera del candado; el único
    # escritor relee y valida al final. INTEGRAR-SIN-AUTOBLOQUEO: push y
    # registro también corren fuera del launch_lock.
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
    campos = {k: v for k, v in data.items() if k not in ("id", "status", "linea_integrada")}
    transicionar(root, request_id, _esperado=data, linea_integrada=head, **campos)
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



def _retirar_linea(root: str, ln: dict, estado: dict, *, forzado: bool,
                   head: str | None = None) -> dict:
    """Retiro común de líneas (LINEA-CIERRE-LIMPIO puntos 1 y 5): worktree con
    unlock + remove, rama local, rama remota si existe y estado del registro.

    Lo usan `cerrar` (tras el merge) y `descartar` con los mismos pasos; solo
    cambian `estado` (closed vs discarded) y `forzado` (el cierre ya está
    integrado; el descarte no). Idempotente: el worktree o la rama ausentes se
    saltan (retiro a medias o a mano), y el siguiente `descartar` lo completa.
    Con `head`, la rama local debe seguir en ese tip (detecta avances
    concurrentes); sin `head` se retira lo que haya (registro closed con
    restos: el merge ya quedó registrado). Asume `launch_lock` tomado.

    Borra, no archiva: guarda el tip local en `sha_final` (y el remoto en
    `sha_remoto` si difería), que basta para recuperar la rama. No crea ningún
    ref `archive/*`. No falla si la rama remota ya no existe (GitHub la borra
    al mergear con `delete_branch_on_merge`).
    """
    import inbox
    project, directory, branch = ln["project"], ln["directory"], ln["branch"]
    if Path(directory).exists():
        git(project, "worktree", "unlock", directory)
        git(project, "worktree", "remove", directory, *(["--force"] if forzado else []))
    ref = f"refs/heads/{branch}"
    presente = subprocess.run(["git", "-C", project, "rev-parse", "--verify", ref],
                              capture_output=True, text=True)
    sha_final = presente.stdout.strip() if presente.returncode == 0 else None
    if sha_final is not None:
        if head is not None and sha_final != head:
            raise ValueError("la rama avanzó durante el retiro")
        git(project, "update-ref", "-d", ref, sha_final)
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
    """Pedidos vivos de `name` cuyo trabajo NO está en el head de la PR mergeada.

    Lo que la PR integró tiene `linea_integrada` ancestro de `pr_head`; un pedido
    lanzado después sigue vivo (sesión del dev, sin integrar) y no aparece en ese
    head. Esos pedidos no se cierran con el merge: la línea queda abierta para su
    entrega (decisión del dueño 2026-11-26: «mergear respeta pedidos vivos»).
    """
    if not pr_head:
        return []
    import pr_watch
    vivos = pr_watch.pedidos_vivos_por_linea(root).get(name, [])
    if not vivos:
        return []
    por_id = {d.get("id"): d for d in _line_requests(root, name)}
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


def close_line(root: str, name: str, integrated_sha: str, db_path: str, synchronize: bool = False,
               *, pr_head: str | None = None) -> dict:
    """Tras el merge del PR de la línea: cierra cada pedido integrado y retira la línea.

    El head de la PR se toma del recibo cuando no se pasa: `mergear --pr` y
    `cerrar --linea` deciden con el mismo dato. Cierra SOLO lo que la PR integró;
    si hay vivos posteriores al head, o la punta avanzó por syncs, deja la línea
    abierta con `cerrados` y `sin_integrar` en vez de retirarla.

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
    if pr_head is None:
        pr_head = _pr_head_de_linea(root, name)
    sha = _commit(project, integrated_sha)
    branch_ref = f"refs/heads/{ln['branch']}"
    local = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch_ref], capture_output=True, text=True)
    head = local.stdout.strip() if local.returncode == 0 else None
    # Criterio de integración: el head de la PR, no la punta (que el sync mueve).
    # Sin PR registrada, la punta es la única cabeza conocida.
    cabeza = pr_head or head
    if cabeza and not _ancestor(project, cabeza, sha):
        raise ValueError(f"el head de la PR {cabeza[:12]} no está en {sha[:12]}: "
                         "mergea con merge commit (no squash ni rebase) y repite")
    punta_contenida = pr_head is None or not head or _ancestor(project, head, sha)
    if synchronize:
        _traer_main(project)
    if not _ancestor(project, sha, git(project, "rev-parse", "refs/heads/main")):
        raise ValueError(f"--integrado {sha[:12]} no está en main: usa un SHA de main que contenga "
                         "el merge (el tip actual o un ancestro posterior al merge) y repite el cierre")
    pending = _line_requests(root, name)
    vivos_tras = _vivos_tras_head(root, name, project, pr_head)

    def en_pr(dato: dict) -> bool:
        """Lo que la PR integró: sin head registrado se cierra todo como siempre."""
        if not pr_head:
            return True
        integrada = dato.get("linea_integrada")
        return bool(integrada) and _ancestor(project, integrada, pr_head)

    closed = [_cierre.close(root, d["id"], sha, db_path)["id"]
              for d in pending if en_pr(d) and d.get("id") not in vivos_tras]
    left = [d["id"] for d in pending if not en_pr(d) or d.get("id") in vivos_tras]
    if vivos_tras or not punta_contenida:
        # Cierre parcial: vivos posteriores al head, o una punta que el merge no
        # contiene (syncs posteriores). Retirar aquí borraría trabajo.
        with inbox.launch_lock(root):
            actual = json.loads(path.read_text())
            if actual.get("status") != "open":
                raise ValueError("la línea cambió durante el cierre parcial")
            actual.update(cerrados=closed, sin_integrar=left)
            if vivos_tras:
                actual["vivos"] = vivos_tras
            escribir_estado(str(path), actual)
        resultado = dict(actual, status="open", cerrados=closed, sin_integrar=left)
        if vivos_tras:
            resultado["vivos"] = vivos_tras
        return resultado
    with inbox.launch_lock(root):
        directory = ln["directory"]
        if Path(directory).exists():
            if _on_line(ln) != head:
                raise ValueError("la línea avanzó durante el cierre")
        return _retirar_linea(
            root, ln, {"status": "closed", "closed": sha,
                       "cerrados": closed, "sin_integrar": left},
            forzado=False, head=head)


def prune_closed_remote_branches(root: str, linea: str | None = None) -> dict:
    """Borra ramas remotas integradas de líneas closed; con `linea`, solo la suya."""
    borradas, conservadas = [], []
    for path in sorted((Path(root) / ".lineas").glob(f"{linea or '*'}.json")):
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
        escribir_estado(str(path), ln)
    return {"borradas": borradas, "conservadas": conservadas}


def discard_line(root: str, name: str, reason: str) -> dict:
    """Retira una línea sin merge: borra su rama, cierra su PR y libera su nombre.

    Un solo retiro con `cerrar` (LINEA-CIERRE-LIMPIO puntos 1 y 5): si el
    registro ya está en `closed` pero quedan rama o worktree vivos, completa
    el retiro en vez de rechazar; si un retiro anterior quedó a medias (rama
    o worktree ausentes), lo que falte se salta y el registro se completa
    igual. Borra, no archiva: el tip queda en `sha_final` del registro (y el
    remoto en `sha_remoto` si difería).
    """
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
    if ln.get("status") == "closed":
        # El cierre dejó rama o worktree vivos: completar el retiro, no rechazar.
        with inbox.launch_lock(root):
            if Path(ln["directory"]).exists():
                _on_line(ln)  # identidad (rama) y limpieza; la base no se compara
            return _retirar_linea(root, ln, {"status": "closed"}, forzado=True)
    if ln.get("status") != "open":
        raise ValueError(f"la línea {name} no está abierta")
    pending = _line_requests(root, name)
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
        name_with_owner = pr_watch._origin_name(origin_url)
        details = json.loads(pr_watch._gh(project, "api", f"repos/{name_with_owner}/pulls/{pr}"))
        if details.get("state") == "open" and details.get("merged") is not True:
            pr_watch._gh(project, "pr", "close", str(pr))
    with inbox.launch_lock(root):
        current = json.loads(path.read_text())
        if current.get("status") != "open":
            raise ValueError("la línea cambió durante el descarte; no se retiró localmente")
        if head is not None:
            actual = subprocess.run(["git", "-C", project, "rev-parse", "--verify", f"refs/heads/{branch}"],
                                    capture_output=True, text=True)
            if actual.returncode != 0 or actual.stdout.strip() != head:
                raise ValueError("la línea cambió durante el descarte; no se retiró localmente")
        # Los recibos devueltos se escriben después: transicionar toma el mismo
        # candado, así que llamarlo aquí lo anidaría.
        devueltos = [d["id"] for d in integrated]
        resultado = _retirar_linea(
            root, ln, {"status": "discarded", "motivo": reason.strip(),
                       "fecha": datetime.now().astimezone().isoformat(timespec="seconds"),
                       "devueltos": devueltos},
            forzado=True, head=head)
    for pid in devueltos:
        data = json.loads(receipt(root, pid).read_text())
        if data.get("status") == "delivered":
            transicionar(root, pid, _quitar=("linea_integrada", "pr", "pr_head", "preview"))
    return resultado
