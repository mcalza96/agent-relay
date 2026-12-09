"""Entrega de un pedido (prepare/deliver) y validación de su base."""
from __future__ import annotations

from contextlib import suppress
from pathlib import Path
import json
import os
import sys
from gate import runner as _gate
from worktree import evidence as _evidencia
from worktree import early_rules as _tempranas
from worktree.pr_boundary import _conciliar_frontera, _exigir_neto_python
from worktree.state import CAMPOS_MARKER, MARKER, _ancestor, _binding, _commit, _entry, _gitdir, _estado, _location, _main_fresco, _validar_blobs, clase_del_pedido, git, line, metadata, receipt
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
    pares = list(installation.entradas_plugins().items())
    vigentes = installation.entradas_vigentes(
        [(relative, _blob(project, base, relative), expected) for relative, expected in pares])
    for (relative, _expected), vigente in zip(pares, vigentes):
        if not vigente:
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


def _exigir_lanzable(gestion: str, entry: dict) -> None:
    """Fila única lanzable y predecesores cerrados (RUST-60: `request.check_launch`); sin fila la crea vía alta."""
    from core import rust_puente
    carga = {"op": "request.check_launch", "gestion": gestion, "id": entry.get("id", ""),
             "ticket": entry.get("ticket"), "linea": entry.get("linea"), "retry": bool(entry.get("retry"))}
    answer = rust_puente.llamar("motor", carga)
    if isinstance(answer.get("sin_fila"), dict) and entry.get("ticket"):
        # RUST-70-STATUS: the row is created natively (`relay status alta`).
        faltante = answer["sin_fila"]
        rc = rust_puente.llamar("status", {
            "op": "alta", "gestion": gestion, "ticket": entry["ticket"],
            "titulo": faltante.get("titulo") or entry["ticket"],
            "pm": entry.get("pm") or ""})["rc"]
        if rc != 0:
            raise ValueError(f"{entry['ticket']}: no se pudo dar de alta la fila")
        answer = rust_puente.llamar("motor", carga)
    if answer.get("error"):
        raise ValueError(answer["error"])


def _exigir_linea_al_dia(root: str, entry: dict, project: str, main: str) -> None:
    """Sincroniza la línea atrasada antes de crear el pedido; solo el conflicto bloquea."""
    if not entry.get("linea"):
        return
    ln = line(root, entry["linea"])
    tip = git(project, "rev-parse", f"refs/heads/{ln['branch']}^{{commit}}")
    if _ancestor(project, main, tip):
        return
    # El aborto del merge automático vive en sync_line, bajo el mismo launch_lock
    # que lo inició. Aquí solo se propaga: un merge ajeno en curso queda intacto.
    sync_line(root, entry["linea"], abort_on_conflict=True)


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
    _exigir_lanzable(gestion, entry)
    if Path(directory).exists():
        raise ValueError("el directorio del pedido ya existe sin metadata válida")
    if rama_pr:
        base = git(project, "rev-parse", f"refs/heads/{branch}^{{commit}}")
    elif entry.get("rama_previa"):
        # RETRY-SIN-PR: el reintento parte de la cabeza previa aunque choque con main.
        base = entry.get("base_previa") or git(project, "rev-parse", f"refs/heads/{entry['rama_previa']}^{{commit}}")
        if not _ancestor(project, main, base):
            print(f"aviso: la base {base[:12]} del intento previo {entry.get('intento_previo')} choca con main ({main[:12]}); se parte de ella de todos modos")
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


def _motor(op: str, **payload) -> dict:
    from core import rust_puente
    answer = rust_puente.llamar("motor", {"op": op, **payload})
    if answer.get("refusal"):
        raise ValueError(answer["refusal"])
    return answer


def pedido_vivo(root: str, request_id: str) -> dict:
    """RUST-60: the request is still launched and its worktree is the launch's (`delivery.live_entry`)."""
    return _motor("delivery.live_entry", entry=_entry(root, request_id))["entry"]


def _validar_entrega(root: str, request_id: str, commit: str, cwd: str) -> tuple[dict, str]:
    """RUST-60: request, head, clean tree and content rules are the binary's (`delivery.validate`).

    The frontier reconcile stays here until its ticket; every failure is reported at once (ENTREGAR-REVISAR).
    """
    answer = _motor("delivery.validate", entry=_entry(root, request_id), commit=commit, cwd=str(cwd),
                    casa=os.environ.get("AGENT_RELAY_DIR") or None)
    entry, sha, errores = answer["entry"], answer["sha"], list(answer.get("errors") or [])
    # FILES-SOLO-SOLAPE: off-estimate Files paths never block; the native op
    # returns them as notices and entregar only prints them for the owning PM.
    for aviso in answer.get("avisos") or []:
        print(aviso)
    try:
        _conciliar_frontera(entry["project"], entry["base"], sha, quien=entry.get("pm"))
    except ValueError as exc:
        errores.append(str(exc))
    if errores:
        raise ValueError("\n".join(errores))
    return entry, sha


def _recibo_previo(root: str, request_id: str, sha: str) -> dict | None:
    """RUST-60: the receipt already delivered for `sha` (`delivery.prior`); RECIBO-LANZADO-ENTREGA."""
    return _motor("delivery.prior", root=str(root), id=request_id, sha=sha)["prior"]


def _superseder_entregas_anteriores(root: str, entry: dict, request_id: str) -> None:
    """Único escritor de `superseded` (SUPERSEDE-AL-ENTREGAR); RUST-60: `delivery.superseded` elige."""
    import messaging.mailbox as inbox
    from messaging import store as _estado
    previos = _motor("delivery.superseded", root=str(root), entry=entry, id=request_id,
                     records=inbox.launch_records(root))["records"]
    for prev in previos:  # un dev vivo se detiene como `descartar --detener`
        if _estado.vivo(_estado.estado_recibo(root, prev)):
            from worktree import close as _cierre
            _cierre._detener(root, prev)
        proyectar_recibo(root, prev["id"], "superseded", superseded_by=request_id)
        with suppress(ValueError):
            _motor("recursos.superseded", root=str(root), id=prev["id"])

def retirar_no_finales(root: str, ticket: str, motivo: str) -> dict:  # RUST-66: native
    from worktree.close import _nativo
    return _nativo("retirar_ticket", root, "--ticket", ticket, "--motivo", motivo)

def completar(root: str, request_id: str, sha: str, puerta: str = "gate verde") -> dict:
    """Fase 2: revalida el HEAD y escribe el recibo bajo `launch_lock`; idempotente por SHA.

    La llama `deliver` y el worker tras el gate verde; las validaciones de contenido ya corrieron en fase 1.
    """
    import messaging.mailbox as inbox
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
        data.update(commit=sha, **({"linea": entry["linea"]} if entry.get("linea") else {}))
    # TRANSICION-UNICA: el único escritor toma el candado, relee y valida.
    campos = {k: v for k, v in data.items() if k != "id"}
    foto = json.loads(r.read_text()) if (r := receipt(root, request_id)).exists() else None  # se completa el de lanzar
    try:  # entregar emits [listo] on accept (SHA + gate state); devs never send it by hand
        import messaging.routing as ruteo
        ticket = entry.get("ticket") or request_id
        ruteo.enviar(root, "tecnico", "dev_worktree", f"[listo] {ticket} {sha} {puerta}",
                     pm=entry.get("pm"), ticket=request_id, objeto=ticket, head=sha)
    except Exception as exc:  # a failed notice stays visible, never silent
        print(f"entregar: [listo] notice to the PM failed ({exc}); delivery not recorded", file=sys.stderr)
        raise ValueError(f"delivery without [listo] notice to the PM: {exc}") from exc
    vigente = proyectar_recibo(root, request_id, "delivered", _esperado=foto, **campos)
    with suppress(ValueError):
        _motor("recursos.delivered", root=str(root), id=request_id)
    _superseder_entregas_anteriores(root, entry, request_id)
    return vigente


def deliver(root: str, request_id: str, commit: str, cwd: str, *, regate: str | None = None, revisar=False) -> dict:
    import gate.queue as gate_cola
    entry, sha = _validar_entrega(root, request_id, commit, cwd)
    try:
        _tempranas.exigir(entry, sha)  # prefirma + gate_reglas, also under --revisar
    except ValueError as exc:
        if revisar or not getattr(exc, "fallos", None):
            raise
        from worktree import base_red  # ROJO-DE-BASE-TEMPRANO: la misma regla que el gate
        if (recibo := base_red.entregar_heredando(root, request_id, entry["project"], entry.get("base"), sha, exc)) is None:
            raise
        return recibo
    if entry.get("base") is not None:  # no base: pre-ticket path skips the early D-228 check
        try:
            _exigir_neto_python(entry, entry["project"], entry["base"], sha)  # D-228 temprano: la misma medida que registrar-pr
        except ValueError as exc:
            texto = str(exc).replace("registrar-pr no registra: ", "", 1).replace("no se corre el gate", "no se encola gate", 1)
            raise ValueError(f"entrega rechazada: {texto}") from exc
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
            if (recibo := base_red.entregar_heredando(root, request_id, entry["project"], entry.get("base"), sha, exc)) is None:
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

def _linea_rust(op: str, **datos) -> dict:
    """`relay request line` (RUST-66 3): un `error` del Rust sale como ValueError."""
    from core import rust_puente
    respuesta = rust_puente.llamar("request line", {"op": op, **datos})
    if "error" in respuesta:
        raise ValueError(respuesta["error"])
    return respuesta


def sync_line(root: str, name: str, *, abort_on_conflict: bool = False) -> dict:
    """Merge de origin/main en la línea bajo launch_lock. RUST-66 3: relay-request::lineas_sync."""
    return _linea_rust("line.sincronizar", root=str(root), nombre=name, abortar=abort_on_conflict)
