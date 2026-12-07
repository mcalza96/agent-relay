#!/usr/bin/env python3
"""Ramas de integración del PM (abrir, integrar, sincronizar, cerrar)."""
from __future__ import annotations

from pathlib import Path
import json
import os
import re
import subprocess
from urllib.parse import quote
from core import receipt_contract as _contrato
from worktree import integrable as integrable; from worktree import state as nucleo
from core.records import TOPE_LINEA, line_requests  # CORTE-CAPAS-BOARD: capa 0
from worktree.state import CAMPOS_MARKER, FINAL, MARKER, _ancestor, _binding, _commit, _entry, _gitdir, _idle, _estado, _line_path, _main_fresco, git, line, receipt, recibos as leer_recibos
from messaging.store import escribir_estado, proyectar_recibo

# TOPE_LINEA y `line_requests` se reexportan desde core.records (CORTE-CAPAS-BOARD).


def _linea_rust(op: str, **datos) -> dict:
    """`relay request line` (RUST-66 3): un `error` del Rust sale como ValueError."""
    from core import rust_puente
    respuesta = rust_puente.llamar("request line", {"op": op, **datos})
    if "error" in respuesta:
        raise ValueError(respuesta["error"])
    return respuesta


def _borrar_rama_remota(project: str, rama: str) -> str | None:
    """Borra origin/<rama> solo si su tip está en origin/main. RUST-66 3: relay-request::lineas_remotas."""
    return _linea_rust("line.borrar_rama_remota", project=project, rama=rama)["motivo"]


def _pr_de_linea(root: str, name: str) -> int | None:
    """PR que congela la línea: la menor de sus pedidos no finales (T-CONGELA). RUST-66 3a/2: relay-request::lineas."""
    from core import rust_puente
    return rust_puente.llamar("request line", {"op": "line.pr_congela", "root": str(root), "nombre": name})["pr"]


def _registro_activo(root: str, nombre: str) -> bool:
    """¿El registro `.lineas/<nombre>.json` existe y su línea sigue activa? Fail-closed: False.

    RUST-66 3a/2: relay-request::lineas::registro_vivo.
    """
    from core import rust_puente
    return rust_puente.llamar("request line", {"op": "line.registro_activo", "root": str(root),
                                               "nombre": nombre})["activo"]


def _pr_abierta_de_linea(root: str, name: str) -> int | None:
    """PR de la línea: la del recibo más reciente que registró una, o None. RUST-66 3a/2: relay-request::lineas."""
    from core import rust_puente
    return rust_puente.llamar("request line", {"op": "line.pr_abierta", "root": str(root), "nombre": name})["pr"]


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



def _on_line(ln: dict) -> str:
    """Valida rama + directorio del worktree de la línea y devuelve su HEAD. RUST-66 3: lineas_sync."""
    return _linea_rust("line.en_linea", ln=ln)["head"]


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
    """La línea tiene worktree vivo (RUST-66 3a/2: relay-request::lineas::destino)."""
    from core import rust_puente
    return rust_puente.llamar("request line", {"op": "line.destino", "root": str(root),
                                               "nombre": nombre})["linea"]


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
    """Merge de origin/main en la línea bajo launch_lock. RUST-66 3: relay-request::lineas_sync."""
    return _linea_rust("line.sincronizar", root=str(root), nombre=name, abortar=abort_on_conflict)


def _retirar_linea(root: str, ln: dict, estado: dict, *, forzado: bool,
                   head: str | None = None) -> dict:
    """Retiro físico de la línea; asume `launch_lock`. RUST-66 3: relay-request::lineas_retiro."""
    nuevo = _linea_rust("line.retirar", root=str(root), ln=ln, estado=estado, forzado=forzado, head=head)
    ln.clear()
    ln.update(nuevo)
    return ln


def close_line(root: str, name: str, integrated_sha: str, db_path: str, synchronize: bool = False,
               *, pr_head: str | None = None) -> dict:
    """Cierra lo que la PR integró y retira la rama si su punta está en main.

    RUST-66 3c: las comprobaciones y la decisión viven en relay-request::lineas_cierre;
    aquí quedan la vida de los pedidos, la sincronización de main y el cierre de cada
    recibo (worktree.close, paso 2 de MD-4).
    """
    import messaging.mailbox as inbox
    import worktree.pr_watch as pr_watch
    from worktree import close as _cierre  # tardío: rompe el ciclo lineas<->cierre
    if not _line_path(root, name).is_file():
        raise ValueError(f"la línea {name} no existe")
    previo = _linea_rust("line.verificar_integrada", root=str(root), nombre=name,
                         integrado=integrated_sha, pr_head=pr_head)
    sha, head = previo["sha"], previo["head"]
    aviso = _cierre._traer_main_con_aviso(line(root, name)["project"]) if synchronize else None
    vivos = pr_watch.pedidos_vivos_por_linea(root).get(name, []) if previo["pr_head"] else []
    plan = _linea_rust("line.decidir_cierre", root=str(root), nombre=name, sha=sha, head=head,
                       pr_head=previo["pr_head"], vivos=vivos)
    closed = [_cierre.close(root, pid, sha, db_path)["id"] for pid in plan["cerrar"]]
    left, vivos_tras = plan["quedan"], plan["vivos"]
    with inbox.launch_lock(root):
        if plan["sin_retiro"]:
            # Decisión «A»: con vivos o con la punta fuera de main no se retira.
            path = _line_path(root, name)
            actual = json.loads(path.read_text())
            actual.update(cerrados=closed, sin_integrar=left, vivos=vivos_tras)
            escribir_estado(str(path), actual)
            hecho = dict(actual, cerrados=closed, sin_integrar=left, vivos=vivos_tras)
        else:
            hecho = _retirar_linea(root, line(root, name),
                                   {"closed": sha, "cerrados": closed, "sin_integrar": left},
                                   forzado=False, head=head)
    return dict(hecho, **{"sin-sincronizar": aviso}) if aviso else hecho


def prune_closed_remote_branches(root: str, linea: str | None = None) -> dict:
    """Borra ramas remotas integradas de las líneas. RUST-66 3: relay-request::lineas_remotas."""
    return _linea_rust("line.podar_remotas", root=str(root), linea=linea)


def discard_line(root: str, name: str, reason: str) -> dict:
    """Retira la línea sin merge: cierra su PR, borra worktree y ramas, libera su nombre.

    Un solo retiro (LINEA-CIERRE-LIMPIO 1 y 5); el tip queda en `sha_final`. RUST-66 3:
    relay-request::lineas_descarte. Aquí quedan la identidad del worktree antes y la
    devolución de recibos después: proyectar_recibo toma el mismo candado.
    """
    from datetime import datetime
    path = _line_path(root, name)
    if (reason or "").strip() and path.is_file():
        ln = json.loads(path.read_text())
        if Path(ln["directory"]).exists():
            _on_line(ln)  # identidad (rama + directorio) y limpieza; la base no se compara
    hecho = _linea_rust("line.descartar", root=str(root), nombre=name, motivo=reason or "",
                        fecha=datetime.now().astimezone().isoformat(timespec="seconds"))
    for pid in hecho["devueltos"]:
        data = json.loads(receipt(root, pid).read_text())
        if data.get("status") == "delivered":
            proyectar_recibo(root, pid, _quitar=("linea_integrada", "pr", "pr_head", "preview"))
    return hecho["linea"]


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
