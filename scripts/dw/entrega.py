"""Entrega de un pedido (prepare/deliver) y validación de su base."""
from __future__ import annotations

from pathlib import Path
import json
import re
import sys
from . import gate as _gate
from . import veredicto as _veredicto
from . import contrato as _contrato
from .frontera_pr import _conciliar_frontera
from .nucleo import DECISIONES, MARKER, _ancestor, _binding, _clean, _commit, _entry, _gitdir, _idle, _estado, _location, _main_fresco, _reporte, _retirar_worktree, _seccion, _validar_blobs, git, line, metadata, receipt
from .transicion import transicionar


def _blob(project: str, base: str, relative: str) -> str:
    """Contenido de una entrada en el commit base; el lote se lee aquí, dentro de la costura."""
    from .nucleo import _lote_de
    contenido = _lote_de(project, base).get(relative)
    if contenido is None:
        raise ValueError(f"la entrada canónica debe estar commiteada en main: {relative}")
    return contenido


def _validar_base_consumidor(project: str, main: str) -> None:
    """Consumidores (D-12): los stubs siguen pasando la validación sin cambios."""
    import install
    _validar_blobs(project, main, install.entries(install.modo(project)))


def _validar_base_auto_hospedada(project: str, base: str, main: str) -> None:
    """En modo auto-hospedado (D-12) la base trae fuentes, no stubs.

    Los cuatro módulos fuente se comparan contra origin/main recién traído
    (D12-BASE), no contra la skill instalada: lo que debe rechazarse es una
    skill desfasada de main, no que la línea cambie el buzón en su ticket.
    Los plugins de OpenCode se comprueban como entradas canónicas en el
    commit base. Solo se mira la base, origin/main y la configuración local;
    nunca el ticket.
    """
    import install
    for relative, expected in install.entradas_plugins().items():
        if not install.entrada_vigente(relative, _blob(project, base, relative), expected):
            raise ValueError(f"la entrada canónica debe estar commiteada en main: {relative}")
    for name in install.MODULOS_FUENTE:
        fuente = install.contenido_fuente(name)
        if fuente is None:
            raise ValueError("sin skill instalada no se valida el modo auto-hospedado")
        if _blob(project, main, f"scripts/{name}{_contrato.EXT}") != fuente.strip():
            raise ValueError(f"la skill está desfasada de origin/main: scripts/{name}{_contrato.EXT}")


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
    import status
    return status.ticket_de_pedido(entry.get("id", ""))


def _exigir_predecesores_cerrados(gestion: str, entry: dict) -> None:
    """Rechaza el lanzamiento si el ticket tiene un predecesor abierto en STATUS.

    Reutiliza `_filas_status` y `_deps_fila` de inbox, y su noción de `cerrados`
    en lanzables: no hay segundo parseo del tablero. Ignora las referencias
    (`M-NNN`, `D-NN`) de la prosa histórica; si el token restante no tiene fila
    en ningún STATUS, la fila está mal: fail-closed pidiendo corregirla. Abierto
    = no tener todas sus filas en closed; al cerrar la del predecesor, el mismo
    pedido pasa sin cambios. La cita de una excepción en la fila lo admite igual.
    """
    import inbox
    ticket = _ticket_de_entry(entry)
    if not ticket:
        return
    filas = inbox._filas_status(gestion)
    propias = [celdas for _epic, t, celdas in filas if t == ticket]
    if not propias:
        return  # la fila única la exige _exigir_fila_lanzable, no esto
    if any(_EXCEPCION_RE.search(" ".join(celdas)) for celdas in propias):
        return
    from lanzables import _lanzables_y_oportunidades_datos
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
    """Rechaza el lanzamiento sin UNA fila lanzable en epic-*/STATUS.md.

    El estado lo deriva `status.estado_derivado`: nadie escribe la celda al
    lanzar. Con --retry se salta el estado, nunca la exigencia de fila única.
    """
    import status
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
    from . import lineas
    # El aborto del merge automático vive en sync_line, bajo el mismo launch_lock
    # que lo inició. Aquí solo se propaga: un merge ajeno en curso queda intacto.
    lineas.sync_line(root, entry["linea"], abort_on_conflict=True)


def prepare(root: str, entry: dict) -> dict:
    """Crea o recupera únicamente el worktree de este pedido, sin tocar el principal."""
    import install
    project = _binding(root, entry.get("project", "")) if entry.get("project") else None
    if project is None:
        raise ValueError("pedido sin project; encola con --repo del proyecto de aplicación")
    errors = install.install(Path(project), check=True)
    if errors:
        raise ValueError("instala las entradas canónicas antes de lanzar: " + ", ".join(errors))
    main = _main_fresco(project)
    auto = install.modo_auto_hospedado(project)
    if not auto:
        _validar_base_consumidor(project, main)
    directory, branch = _location(project, entry["id"])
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
    if entry.get("linea"):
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
    git(project, "worktree", "add", "-b", branch, directory, base)
    # El lock de Git añade protección aun frente a limpiadores que no conocen la metadata.
    git(project, "worktree", "lock", "--reason", "pedido pendiente de integración y gate", directory)
    data = {"id": entry["id"], "project": project, "branch": branch, "base": base,
            "gestion": str(Path(root).resolve().parent), "directory": directory}
    gd = _gitdir(directory)
    assert gd is not None
    (gd / MARKER).write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")
    _estado(project, directory)
    return data


# 2026-11-13: de 31 devoluciones de una semana, varias fueron de forma y se revisaban a mano: el
# reporte copiado dentro de la rama, el reporte sin el SHA entregado, la base vieja. entregar lo
# comprueba una vez para todos.
def _cambiados(entry: dict, sha: str) -> list:
    return git(entry["project"], "diff", "--name-only", entry["base"], sha).splitlines()


def _sin_copias_de_gestion(entry: dict, sha: str) -> None:
    gestion = Path(entry["gestion"]).resolve()
    if gestion == Path(entry["project"]).resolve():
        return
    blob = lambda *a: git(entry["project"], *a)  # COPIA-POR-HASH (M-4220): copia = misma ruta y mismo contenido
    copias = [p for p in _cambiados(entry, sha)
              if (gestion / p).is_file() and blob("ls-tree", "--object-only", sha, "--", p) == blob("hash-object", str(gestion / p))]
    if copias:
        raise ValueError("la rama trae copias de archivos de gestión: " + ", ".join(copias[:5]) +
                         ". Los reportes y capturas viven solo en gestión; sácalos de la rama con git rm.")


def _reporte_cita(entry: dict, sha: str) -> None:
    reporte = _reporte(entry)
    if reporte is None:
        return
    if not reporte.is_file():
        raise ValueError(f"falta el reporte {reporte}: escríbelo con el SHA {sha[:8]} antes de entregar")
    texto = reporte.read_text(encoding="utf-8", errors="replace")
    if sha[:8] not in texto:
        raise ValueError(f"el reporte {reporte} no cita el SHA entregado {sha[:8]}")
    if _seccion(reporte, DECISIONES) is None:
        raise ValueError(f"el reporte {reporte} no trae `## {DECISIONES}`: lista lo que decidiste sin que "
                         "el ticket lo pidiera (dependencias, compatibilidad, alcance) o escribe «Ninguna».")


def _avisar_base_vieja(root: str, entry: dict, sha: str) -> None:
    if entry.get("linea"):
        target, via = f"refs/heads/{line(root, entry['linea'])['branch']}", f"integrar y `{_contrato.HERRAMIENTA} linea sincronizar`"
    else:
        target, via = "refs/heads/main", f"`{_contrato.HERRAMIENTA} reubicar`"
    try:
        tip = git(entry["project"], "rev-parse", target)
    except Exception:
        return
    if tip == entry["base"]:
        return
    otros = set(git(entry["project"], "diff", "--name-only", entry["base"], tip).splitlines())
    choques = sorted(otros & set(_cambiados(entry, sha)))
    if choques:
        print(f"aviso: {target[11:]} cambió {', '.join(choques[:5])} desde tu base {entry['base'][:8]}. "
              f"Revisa si tu cambio sigue vigente; el PM lo lleva con {via}.", file=sys.stderr)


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
    _clean(entry["directory"])
    _sin_copias_de_gestion(entry, sha)
    _reporte_cita(entry, sha)
    # FRONTERA-EN-ENTREGAR: solo conciliar (violación sin deuda, entrada muerta)
    # sobre el commit y su base; crecer se mide en registrar-pr, no aquí.
    _conciliar_frontera(entry["project"], entry["base"], sha, quien=entry.get("pm"))
    return entry, sha


def _recibo_previo(root: str, request_id: str, sha: str) -> dict | None:
    # RECIBO-LANZADO-ENTREGA: el recibo de lanzamiento (sin commit) no es una entrega: se completa.
    path = receipt(root, request_id)
    old = json.loads(path.read_text()) if path.exists() else {}
    if old.get("commit") not in (None, sha):
        raise ValueError("el pedido ya tiene otro commit entregado")
    return old if old.get("commit") else None


def _superseder_entregas_anteriores(root: str, entry: dict, request_id: str) -> None:
    """Único escritor de `superseded`: el relanzamiento reemplaza al intento anterior.

    SUPERSEDE-AL-ENTREGAR (PR 328): marcarlo al lanzar dejaba una línea con PR
    sin pedidos. Solo la entrega `delivered` del mismo ticket cuenta; las demás
    se dejan intactas, bajo el mismo `launch_lock` que el recibo.
    """
    if not entry.get("retry") or not entry.get("ticket"):
        return
    import inbox
    for prev in inbox.launch_records(root):
        pid = prev.get("id")
        if not pid or pid == request_id or prev.get("ticket") != entry["ticket"]:
            continue
        path = receipt(root, pid)
        if not path.exists():
            continue
        data = json.loads(path.read_text(encoding="utf-8"))
        if data.get("status") != "delivered":
            continue
        transicionar(root, pid, "superseded", superseded_by=request_id)


def completar(root: str, request_id: str, sha: str, rojo_heredado: list | None = None) -> dict:
    """Fase 2 de entregar: revalida el HEAD y escribe el recibo bajo `launch_lock`.

    La llama `deliver` (arbol ya verde, en el mismo proceso) y el worker de la
    cola (tras el gate verde). Idempotente por SHA (reentrega: sin gate). Las
    validaciones de contenido (limpieza, copias de gestion, reporte) ya
    corrieron en la fase 1: el commit es inmutable y no se repiten.
    """
    import inbox
    entry = pedido_vivo(root, request_id)
    sha = _commit(entry["project"], sha)
    with inbox.launch_lock(root):
        if git(entry["directory"], "rev-parse", "HEAD") != sha or sha == entry["base"]:
            raise ValueError("el HEAD cambió durante el gate; repite la entrega")
        git(entry["project"], "merge-base", "--is-ancestor", entry["base"], sha)
        old = _recibo_previo(root, request_id, sha)
        if old is not None:
            return old
        data = {key: entry[key] for key in ("id", "project", "branch", "base", "gestion", "directory", "session")}
        data.update(commit=sha, **({"rojo_heredado": rojo_heredado} if rojo_heredado else {}))
        if entry.get("linea"):
            data["linea"] = entry["linea"]
    # TRANSICION-UNICA: el único escritor toma el candado, relee y valida.
    campos = {k: v for k, v in data.items() if k != "id"}
    foto = json.loads(r.read_text()) if (r := receipt(root, request_id)).exists() else None  # se completa el de lanzar
    vigente = transicionar(root, request_id, "delivered", _esperado=foto, **campos)
    _superseder_entregas_anteriores(root, entry, request_id)
    return vigente


def deliver(root: str, request_id: str, commit: str, cwd: str, *, regate: str | None = None) -> dict:
    import gate_cola
    # ENTREGA-DOS-NIVELES + VEREDICTO-POR-ARBOL: con veredicto vigente del árbol no se encola.
    entry, sha = _validar_entrega(root, request_id, commit, cwd)
    old = _recibo_previo(root, request_id, sha)
    if old is not None:
        return old  # reentrega idempotente: sin gate
    _avisar_base_vieja(root, entry, sha)
    tree = git(entry["project"], "rev-parse", f"{sha}^{{tree}}")
    v = None if regate else _veredicto.vigente(entry["project"], tree, "seleccion")
    if v is not None and v["resultado"] == "rojo":
        return _gate.entrega_en_rojo(root, entry, sha, v["fila"], completar)
    marca = not regate and _gate._verdes(entry["project"], tree)
    if v is not None or marca:
        try:
            if marca: _gate.gate(entry["project"], sha, ticket=entry.get("ticket"), etapa="entrega")  # fila `cache`
        except ValueError as exc:
            raise ValueError(f"entrega rechazada: gate en rojo sobre {sha[:12]}; no se escribe el recibo. "
                             f"Corrige y repite la entrega. {exc}") from exc
        return completar(root, request_id, sha)
    pedido = gate_cola.encolar(
        entry["project"], sha=sha, tipo="entrega", ticket=entry.get("ticket"),
        clase="mejora", quien=entry.get("pm"), etapa="entrega",
        gate_base=_gate._destino_entrega(root, entry), root=root, request_id=request_id, regate=regate)
    return {"id": request_id, "status": "gate-encolado", "sha": sha, "gate_pedido": pedido["id"],
            "siguiente": "avisa a tu PM y termina; el veredicto del gate le llega al PM"}


def _sin_vivos(root: str, entry: dict, resultado: dict) -> dict:
    """LINEA-HUERFANA: retira la línea al quedar sin pedidos vivos ni PR abierta."""
    nombre = entry.get("linea")
    if not nombre:
        return resultado
    from . import lineas
    import inbox, pr_watch
    try:
        abierta = inbox._linea_activa(json.loads(lineas._line_path(root, nombre).read_text()))
    except (OSError, ValueError):
        abierta = False
    vivos = pr_watch.pedidos_vivos_por_linea(root).get(nombre)
    pr = lineas._pr_abierta_de_linea(root, nombre)
    if (abierta and not vivos
            and (pr is None or lineas._pr_sigue_abierta(entry["project"], pr) is False)):
        lineas.discard_line(root, nombre, "sin pedidos vivos")
    return resultado


def abort(root: str, request_id: str, motivo: str, db_path: str) -> dict:
    """Salida pre-entrega: detiene el dev y libera el pedido sin entrega.

    CUELLOS.md: `reubicar`/`descartar` exigen commit, así que una base vieja no
    tenía salida. Con recibo se rechaza; exige dev idle y retira worktree/rama.
    """
    import inbox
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
            git(entry["project"], "update-ref", "-d", f"refs/heads/{entry['branch']}", tip)
        resultado = {"id": request_id, "status": "abortado", "motivo": motivo.strip(),
                     "fecha": datetime.now().astimezone().isoformat(timespec="seconds"),
                     "directory": directory, "branch": entry["branch"]}
    return _sin_vivos(root, entry, resultado)
