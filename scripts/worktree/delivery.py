"""Entrega de un pedido (prepare/deliver) y validación de su base."""
from __future__ import annotations

from pathlib import Path
from worktree import branch_guard
import fnmatch
import json
import re
import sys
from gate import runner as _gate
from worktree import evidence as _evidencia
from core import receipt_contract as _contrato
from worktree import batch as _lote  # LOTE-CHICOS: la decisión al entregar vive en el módulo de lotes
from worktree import early_rules as _tempranas
from worktree import lines as _lineas
from worktree.pr_boundary import _conciliar_frontera
from worktree.state import CAMPOS_MARKER, DECISIONES, FINAL, MARKER, _ancestor, _binding, _clean, _commit, _entry, _gitdir, _idle, _estado, _location, _main_fresco, _reporte, _retirar_worktree, _seccion, _validar_blobs, clase_del_pedido, git, line, metadata, receipt, refmain
from messaging.store import proyectar_recibo

def _blob(project: str, base: str, relative: str) -> str:
    """Contenido de una entrada en el commit base; el lote se lee aquí, dentro de la costura."""
    from worktree.state import _lote_de
    contenido = _lote_de(project, base).get(relative)
    if contenido is None:
        raise ValueError(f"la entrada canónica debe estar commiteada en main: {relative}")
    return contenido


def _validar_base_consumidor(project: str, main: str) -> None:
    """Consumidores (D-12): los stubs siguen pasando la validación sin cambios."""
    from core import installation
    _validar_blobs(project, main, installation.entries(installation.modo(project)))


def _validar_base_auto_hospedada(project: str, base: str, main: str) -> None:
    """Base auto-hospedada (D-12): fuentes contra origin/main, plugins contra el commit base.

    No contra la skill instalada: se rechaza una skill desfasada de main, no un buzón cambiado en el ticket.
    """
    from core import installation
    for relative, expected in installation.entradas_plugins().items():
        if not installation.entrada_vigente(relative, _blob(project, base, relative), expected):
            raise ValueError(f"la entrada canónica debe estar commiteada en main: {relative}")
    for name in installation.MODULOS_FUENTE:
        fuente = installation.contenido_fuente(name)
        if fuente is None: raise ValueError("sin skill instalada no se valida el modo auto-hospedado")
        relativa = installation.ruta_fuente(name)
        # La fuente real no es una entrada generada: no está en el lote de
        # `_blob` (rutas de `entries`), se lee directo del commit de main.
        try:
            en_main = _blob(project, main, relativa)
        except ValueError:
            try:
                en_main = git(project, "show", f"{main}:{relativa}")
            except Exception:
                en_main = None
        if (en_main or "").strip() != fuente.strip():
            raise ValueError(f"la skill está desfasada de origin/main: {relativa}")


# EJEC-LF (dueño M-396, PO M-154): ningún dev sin fila en STATUS. Todo lanzamiento
# pasa por prepare: se exige UNA fila del ticket y un estado derivado lanzable.
# `deferred`/`dropped` son decisiones a mano; `closed` se deriva de main. Un
# reintento explícito (--retry) salta el estado pero no la fila única.
NO_LANZABLE = ("deferred", "dropped", "closed")

# LANZAR-DEPENDENCIAS (dueño 2026-11-21): la excepción se cita en la propia
# fila del tablero: `[decisión-dueño] M-NNN` o `decisiones/<archivo>.md`.
_EXCEPCION_RE = re.compile(r"\[decisi[oó]n-due[ñn]o\]\s*M-\d+|decisiones/[\w./-]+\.md",
                           re.IGNORECASE)

# R2: la prosa histórica de «depende» cita mensajes y decisiones (M-3002, D-24)
# con forma de ticket. Son referencias, no predecesores: nunca estarán closed.
_REFERENCIA_RE = re.compile(r"(?:M|D)-\d+", re.IGNORECASE)


def _ticket_de_entry(entry: dict) -> str | None:
    """Ticket del pedido: el campo explícito o el prefijo del id (como en STATUS)."""
    ticket = entry.get("ticket")
    if ticket:
        return ticket
    import board.status as status
    return status.ticket_de_pedido(entry.get("id", ""))


def _exigir_predecesores_cerrados(gestion: str, entry: dict) -> None:
    """Predecesor abierto en STATUS = no tener todas sus filas en closed.

    Reusa `_filas_status`/`_deps_fila` de inbox y los `cerrados` de lanzables. Ignora referencias
    (`M-NNN`, `D-NN`); token sin fila es fail-closed. Una excepción citada lo admite igual.
    """
    import messaging.mailbox as inbox
    ticket = _ticket_de_entry(entry)
    if not ticket:
        return
    filas = inbox._filas_status(gestion)
    propias = [celdas for _epic, t, celdas in filas if t == ticket]
    if not propias:
        return  # la fila única la exige _exigir_fila_lanzable, no esto
    if any(_EXCEPCION_RE.search(" ".join(celdas)) for celdas in propias):
        return
    from board.launchable import _lanzables_y_oportunidades_datos
    por_ticket, cerrados = _lanzables_y_oportunidades_datos(filas, entry=entry, gestion=gestion)
    # Las referencias no son dependencias; lo que queda debe ser un ticket real.
    deps = sorted({d for celdas in propias
                   for d in inbox._deps_fila(celdas, ticket)
                   if not _REFERENCIA_RE.fullmatch(d)})
    inexistentes = [d for d in deps if d not in por_ticket and d not in cerrados]  # archivada = existe y cerrada
    if inexistentes:
        raise ValueError(f"dependencia inexistente {inexistentes[0]}: corrige la fila")
    abiertos = [d for d in deps if d not in cerrados]
    if abiertos:
        raise ValueError(
            f"{ticket} no se lanza: predecesor abierto {', '.join(abiertos)}; "
            "cita [decisión-dueño] M-NNN o decisiones/<archivo>.md en la fila, "
            "o espera a que cierre")


def _exigir_fila_lanzable(gestion: str, entry: dict) -> None:
    """Exige UNA fila en epic-*/STATUS.md; el estado lo deriva `status.estado_derivado`.

    Con --retry se salta el estado, nunca la exigencia de fila única.
    """
    import board.status as status
    ticket = _ticket_de_entry(entry)
    if not ticket:
        return
    if not status.hay_status(gestion):
        return  # sin STATUS no hay fuente que exigir (fixtures sin gestión real)
    filas = status._filas(gestion, ticket)
    if not filas:
        raise ValueError(f"agrega la fila de {ticket} en epic-*/STATUS.md antes de lanzar")
    if len(filas) != 1:
        raise ValueError(f"{ticket} tiene {len(filas)} filas en epic-*/STATUS.md; lanzar exige una sola")
    if entry.get("retry"):
        return
    estado = status.estado_derivado(ticket, gestion)
    if estado in NO_LANZABLE:
        raise ValueError(f"la fila de {ticket} está en «{estado}»; no es lanzable"
                         " (deferred/dropped son a mano, closed se deriva de main)")


def _exigir_linea_al_dia(root: str, entry: dict, project: str, main: str) -> None:
    """Sincroniza la línea atrasada antes de crear el pedido; solo el conflicto bloquea."""
    if not entry.get("linea"):
        return
    ln = line(root, entry["linea"])
    tip = git(project, "rev-parse", f"refs/heads/{ln['branch']}^{{commit}}")
    if _ancestor(project, main, tip):
        return
    from worktree import lines as lineas
    # El aborto del merge automático vive en sync_line, bajo el mismo launch_lock
    # que lo inició. Aquí solo se propaga: un merge ajeno en curso queda intacto.
    lineas.sync_line(root, entry["linea"], abort_on_conflict=True)


def prepare(root: str, entry: dict) -> dict:
    """Crea o recupera únicamente el worktree de este pedido, sin tocar el principal."""
    from core import installation
    project = _binding(root, entry.get("project", "")) if entry.get("project") else None
    if project is None:
        raise ValueError("pedido sin project; encola con --repo del proyecto de aplicación")
    errors = installation.instalar(Path(project), check=True)
    if errors:
        raise ValueError("instala las entradas canónicas antes de lanzar: " + ", ".join(errors))
    main = _main_fresco(project)
    auto = installation.modo_auto_hospedado(project)
    if not auto:
        _validar_base_consumidor(project, main)
    rama_pr = entry.get("rama_pr")
    directory, branch = _location(project, entry["id"])
    if rama_pr:
        branch = rama_pr  # RETRY-MISMA-PR: el worktree nace en la rama de la PR abierta
    current = metadata(directory) if Path(directory).exists() else None
    if current:
        expected = {"id": entry["id"], "project": project, "branch": branch,
                    "gestion": str(Path(root).resolve().parent), "directory": directory}
        if any(current.get(key) != value for key, value in expected.items()):
            raise ValueError("el directorio existente pertenece a otro pedido")
        return current
    gestion = str(Path(root).resolve().parent)
    # Antes de mover la fila a in progress: un predecesor abierto no crea worktree.
    _exigir_predecesores_cerrados(gestion, entry)
    _exigir_fila_lanzable(gestion, entry)
    if Path(directory).exists():
        raise ValueError("el directorio del pedido ya existe sin metadata válida")
    if rama_pr:
        base = git(project, "rev-parse", f"refs/heads/{branch}^{{commit}}")
    elif entry.get("linea"):
        ln = line(root, entry["linea"])
        if ln["project"] != project or ln["pm"] != entry.get("pm"):
            raise ValueError(f"la línea {entry['linea']} es de otro PM o proyecto")
        _exigir_linea_al_dia(root, entry, project, main)
        base = git(project, "rev-parse", f"refs/heads/{ln['branch']}^{{commit}}")
    else:
        base = main
    if auto:
        _validar_base_auto_hospedada(project, base, main)
    Path(directory).parent.mkdir(parents=True, exist_ok=True)
    if rama_pr:
        git(project, "worktree", "add", "--force", directory, branch)
    else:
        git(project, "worktree", "add", "-b", branch, directory, base)
    # El lock de Git añade protección aun frente a limpiadores que no conocen la metadata.
    git(project, "worktree", "lock", "--reason", "pedido pendiente de integración y gate", directory)
    # BUILD-COMPARTIDO: cualquier `cargo` del dev usa la caché del repo.
    from core import build_cache
    build_cache.fijar_en_worktree(directory)
    valores = {"id": entry["id"], "project": project, "branch": branch, "base": base,
               "gestion": str(Path(root).resolve().parent), "directory": directory}
    data = {key: valores[key] for key in CAMPOS_MARKER}
    if rama_pr:
        data["rama_pr"] = rama_pr
    gd = _gitdir(directory)
    assert gd is not None
    (gd / MARKER).write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
    _estado(project, directory)
    return data


# 2026-11-13: de 31 devoluciones, varias fueron de forma (reporte copiado, sin SHA, base vieja);
# entregar lo comprueba una vez para todos.
def _cambiados(entry: dict, sha: str) -> list:
    # Tres puntos = merge-base(origin/main, sha)..sha; sin él, base del pedido.
    try: return git(entry["project"], "diff", "--name-only", f"{refmain.REMOTO}...{sha}").splitlines()
    except ValueError: return git(entry["project"], "diff", "--name-only", entry["base"], sha).splitlines()


def _sin_copias_de_gestion(entry: dict, sha: str) -> None:
    gestion = Path(entry["gestion"]).resolve()
    if gestion == Path(entry["project"]).resolve():
        return
    blob = lambda *a: git(entry["project"], *a)  # COPIA-POR-HASH (M-4220): copia = misma ruta y mismo contenido
    copias = [p for p in _cambiados(entry, sha) if (gestion / p).is_file() and blob("ls-tree", "--object-only", sha, "--", p) == blob("hash-object", str(gestion / p))]
    if copias:
        raise ValueError("la rama trae copias de archivos de gestión: " + ", ".join(copias[:5]) +
                         ". Los reportes y capturas viven solo en gestión; sácalos de la rama con git rm.")


def _reporte_cita(entry: dict, sha: str) -> None:
    reporte = _reporte(entry)
    if reporte is None:
        return
    if not reporte.is_file(): raise ValueError(f"falta el reporte {reporte}: escríbelo con el SHA {sha[:8]} antes de entregar")
    texto = reporte.read_text(encoding="utf-8", errors="replace")
    if sha[:8] not in texto:
        raise ValueError(f"el reporte {reporte} no cita el SHA entregado {sha[:8]}")
    if _seccion(reporte, DECISIONES) is None:
        raise ValueError(f"el reporte {reporte} no trae `## {DECISIONES}`: lista lo que decidiste sin que "
                         "el ticket lo pidiera (dependencias, compatibilidad, alcance) o escribe «Ninguna».")


def _files_vs_decisiones(entry: dict, sha: str, root: str) -> None:
    """FILES-ESTIMACION: fuera de Files solo pasa lo nombrado en `## Decisiones fuera del ticket`."""
    ticket = _ticket_de_entry(entry)
    if not ticket:
        return
    gestion = entry.get("gestion") or str(Path(root).resolve().parent)
    from board.launchable import _archivos_ticket, _ruta_relativa
    declarados = {_ruta_relativa(gestion, a) for a in _archivos_ticket(gestion, ticket)[1]}
    if not declarados:
        return  # sin estimación declarada no hay lista con qué comparar
    texto = _seccion(_reporte(entry), DECISIONES) or ""
    nombrados = {_ruta_relativa(gestion, m.group(1) or m.group(2)) for m in re.finditer(r"`([^`]+)`|([^\s,;:]+/[^\s,;:]+)", texto)}
    faltan = sorted(p for p in {_ruta_relativa(gestion, p) for p in _cambiados(entry, sha)} - nombrados if not any(fnmatch.fnmatchcase(p, d) for d in declarados))
    if faltan:
        raise ValueError(f"el diff trae rutas fuera de Files sin nombrar en `## {DECISIONES}`: " + ", ".join(faltan))


def pedido_vivo(root: str, request_id: str) -> dict:
    """El pedido sigue lanzado y su worktree es el del lanzamiento; si no, ValueError."""
    entry = _entry(root, request_id)
    if not (meta := metadata(entry["directory"])) or any(meta.get(k) != entry.get(k) for k in meta):
        raise ValueError("metadata no coincide con el lanzamiento")
    return entry


def _validar_entrega(root: str, request_id: str, commit: str, cwd: str) -> tuple[dict, str]:
    entry = pedido_vivo(root, request_id)
    if Path(cwd).resolve() != Path(entry["directory"]).resolve():
        raise ValueError("la entrega debe ejecutarse desde el worktree del pedido")
    sha = _commit(entry["project"], commit)
    if git(entry["directory"], "rev-parse", "HEAD") != sha or sha == entry["base"]:
        raise ValueError("el commit entregado debe ser el HEAD nuevo del worktree")
    git(entry["project"], "merge-base", "--is-ancestor", entry["base"], sha)
    errores = []  # ENTREGAR-REVISAR: every rule at once; FRONTERA-EN-ENTREGAR only reconciles, growth is registrar-pr's
    for regla in (lambda: _clean(entry["directory"]), lambda: _sin_copias_de_gestion(entry, sha), lambda: _reporte_cita(entry, sha),
                  lambda: _files_vs_decisiones(entry, sha, root), lambda: _conciliar_frontera(entry["project"], entry["base"], sha, quien=entry.get("pm"))):
        try: regla()
        except ValueError as exc: errores.append(str(exc))
    if errores: raise ValueError("\n".join(errores))
    return entry, sha


def _recibo_previo(root: str, request_id: str, sha: str) -> dict | None:
    # RECIBO-LANZADO-ENTREGA: el recibo de lanzamiento (sin commit) no es una entrega: se completa.
    path = receipt(root, request_id)
    old = json.loads(path.read_text()) if path.exists() else {}
    if old.get("commit") not in (None, sha):
        raise ValueError("el pedido ya tiene otro commit entregado")
    return old if old.get("commit") else None


def _superseder_entregas_anteriores(root: str, entry: dict, request_id: str) -> None:
    """Único escritor de `superseded`: al entregar se supera el intento no final del ticket.

    SUPERSEDE-AL-ENTREGAR (PR 328): marcarlo al lanzar dejaba una línea con PR sin pedidos.
    """
    if not entry.get("retry") or not entry.get("ticket"):
        return
    import messaging.mailbox as inbox
    for prev in inbox.launch_records(root):
        pid = prev.get("id")
        if not pid or pid == request_id or prev.get("ticket") != entry["ticket"]:
            continue
        path = receipt(root, pid)
        if not path.exists():
            continue
        data = json.loads(path.read_text(encoding="utf-8"))
        if data.get("status") in FINAL:
            continue
        from messaging import store as _estado  # un dev vivo se detiene como `descartar --detener`
        if _estado.vivo(_estado.estado_recibo(root, prev)):
            from worktree import close as _cierre
            _cierre._detener(root, prev)
        proyectar_recibo(root, pid, "superseded", superseded_by=request_id)


def retirar_no_finales(root: str, ticket: str, motivo: str, db_path: str) -> dict:
    """Punto de entrada del comando: el retiro vive en `cierre`, sin import cruzado."""
    from worktree import close as _cierre
    return _cierre.retirar_no_finales(root, ticket, motivo, db_path)


def completar(root: str, request_id: str, sha: str) -> dict:
    """Fase 2: revalida el HEAD y escribe el recibo bajo `launch_lock`; idempotente por SHA.

    La llama `deliver` y el worker tras el gate verde; las validaciones de contenido ya corrieron en fase 1.
    """
    import messaging.mailbox as inbox
    entry = pedido_vivo(root, request_id)
    sha = _commit(entry["project"], sha)
    decision = _lote.al_entregar(root, entry, sha)  # ANTES del candado: open_line lo toma
    with inbox.launch_lock(root):
        if git(entry["directory"], "rev-parse", "HEAD") != sha or sha == entry["base"]:
            raise ValueError("el HEAD cambió durante el gate; repite la entrega")
        git(entry["project"], "merge-base", "--is-ancestor", entry["base"], sha)
        old = _recibo_previo(root, request_id, sha)
        if old is not None:
            return old
        data = {key: entry[key] for key in ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(commit=sha, **_lote.campos(entry, decision))
    # TRANSICION-UNICA: el único escritor toma el candado, relee y valida.
    campos = {k: v for k, v in data.items() if k != "id"}
    foto = json.loads(r.read_text()) if (r := receipt(root, request_id)).exists() else None  # se completa el de lanzar
    vigente = proyectar_recibo(root, request_id, "delivered", _esperado=foto, **campos)
    _superseder_entregas_anteriores(root, entry, request_id)
    return vigente


def deliver(root: str, request_id: str, commit: str, cwd: str, *, regate: str | None = None, revisar=False) -> dict:
    import gate.queue as gate_cola
    # ENTREGA-DOS-NIVELES + VEREDICTO-POR-ARBOL: con veredicto vigente del árbol no se encola.
    entry, sha = _validar_entrega(root, request_id, commit, cwd)
    _tempranas.exigir(entry, sha)  # prefirma + gate_reglas, also under --revisar
    if revisar or (old := _recibo_previo(root, request_id, sha)) is not None:  # --revisar: no gate, no receipt
        return {"id": request_id, "sha": sha, "status": "listo-para-entregar"} if revisar else old  # reentrega idempotente: sin gate
    tree = git(entry["project"], "rev-parse", f"{sha}^{{tree}}")
    v = None if regate else _evidencia.evidencia_verde(entry["project"], tree)
    marca = not regate and _gate._verdes(entry["project"], tree)
    if v is not None or marca:
        try:
            if marca: _gate.gate(entry["project"], sha, ticket=entry.get("ticket"), etapa="entrega")  # fila `cache`
        except ValueError as exc:
            from worktree import base_red  # ENTREGA-ROJO-DE-BASE: la misma regla que el gate encolado
            if (recibo := base_red.entregar_heredando(root, request_id, entry["project"], entry["base"], sha, exc)) is None:
                raise ValueError(f"entrega rechazada: gate en rojo sobre {sha[:12]}; no se escribe el recibo. "
                                 f"Corrige y repite la entrega. {exc}") from exc
            return recibo
        return completar(root, request_id, sha)
    pedido = gate_cola.encolar(
        entry["project"], sha=sha, tipo="entrega", ticket=entry.get("ticket"),
        clase=clase_del_pedido(entry), quien=entry.get("pm"), etapa="entrega",
        gate_base=_gate._destino_entrega(root, entry), root=root, request_id=request_id, regate=regate)
    return {"id": request_id, "status": "gate-encolado", "sha": sha, "gate_pedido": pedido["id"],
            "siguiente": "avisa a tu PM y termina; el veredicto del gate le llega al PM"}


def abort(root: str, request_id: str, motivo: str, db_path: str) -> dict:
    """Salida pre-entrega: exige dev idle, retira worktree/rama y rechaza si ya hay recibo.

    CUELLOS.md: `reubicar`/`descartar` exigen commit; una base vieja no tenía salida.
    """
    import messaging.mailbox as inbox
    from datetime import datetime
    if not motivo or not motivo.strip():
        raise ValueError("abortar exige --motivo no vacío")
    with inbox.launch_lock(root):
        entry = _entry(root, request_id)
        path = receipt(root, request_id)
        if path.exists():
            raise ValueError("el pedido ya tiene una entrega con commit; no se aborta: usa descartar o cerrar")
        _idle(root, entry, db_path)
        directory = entry["directory"]
        if not Path(directory).exists():
            raise ValueError("el pedido no tiene worktree: nada que abortar")
        pedido_vivo(root, request_id)
        _retirar_worktree(entry["project"], directory, forzado=True)
        try:
            tip = git(entry["project"], "rev-parse", f"refs/heads/{entry['branch']}^{{commit}}")
        except ValueError:
            tip = None
        if tip is not None:
            branch_guard.delete_branch_if_free(entry["project"], f"refs/heads/{entry['branch']}", tip, excluir=directory, git=git)
        resultado = {"id": request_id, "status": "abortado", "motivo": motivo.strip(),
                     "fecha": datetime.now().astimezone().isoformat(timespec="seconds"),
                     "directory": directory, "branch": entry["branch"]}
    return _lineas.retirar_si_huerfana(root, entry, resultado)
