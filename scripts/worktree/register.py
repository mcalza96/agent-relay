"""Registro de PR y helpers de preview previo al merge."""
from __future__ import annotations

from core import main as refmain
from pathlib import Path
import json
import re
import sys
from core import receipt_contract as _contrato
from worktree.freeze import _congelado
from worktree.pr_boundary import _exigir_frontera, _frontera_en  # re-export: el módulo de cierre lo importa de aquí
from gate.runner import _previa_fusion, _rojo_sin_fix, _traer_revision
from gate.red import sin_rojo_vigente
from worktree.lines import line_requests
from worktree.state import DECISIONES, _ancestor, _commit, _entry, _integrated, _reporte, _ruta_ticket, _seccion, es_de_adapter, git, line, receipt, recibos as leer_recibos
from worktree.transition import transicionar
from core.records import pedidos_de_pr  # CORTE-CAPAS-MAILBOX: capa 0
from gate.locks import borrados_de_pr, encargo_candados, parte_candados  # R5: nombres públicos del módulo dueño

MOTIVO_SHA_REVISADO = "el SHA revisado no corresponde al head real del PR"
REGLA_REINTENTABLE = "registrar"


def es_reintentable(regla: object, motivo: object) -> bool:
    """Motivos que el motor resuelve solo: no despiertan al PM antes del tope.

    AVISO-MOTOR-UNA-VEZ: el SHA revisado de `registrar` se arregla con reubicar
    + re-registrar; el motivo queda en el recibo y el PM solo recibe un aviso
    si persiste tras el tope. Otras reglas avisan como antes.
    """
    return (regla == REGLA_REINTENTABLE and isinstance(motivo, str)
            and motivo.startswith(MOTIVO_SHA_REVISADO))


def _decisiones_entrega(reporte: Path | None, shas: tuple = ()) -> tuple[str | None, bool]:
    """Decisiones de la ronda del head registrado, e identificadas (AVISOS-VIEJOS).

    Marca SHA (completo/prefijo) o, sin marca, la primera ronda. Sin reporte,
    (None, True); si la ronda del head no cita decisiones ajenas, no se citan.
    """
    if reporte is None or not reporte.is_file():
        return None, True
    try:
        texto = reporte.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None, True
    decs = list(re.finditer(
        rf"(?m)^#{{2,4}}\s*{re.escape(DECISIONES)}\s*\n(.*?)(?=^#{{1,4}}\s|\Z)",
        texto, re.M | re.S))

    def contenido(m) -> str | None:
        decisiones = " ".join(m.group(1).split())[:600]
        if re.fullmatch(r"(?i)ningun[ao]\.?", decisiones or ""):
            return None
        return decisiones or None

    if not decs:
        return None, True
    marcas = set()
    for sha in shas:
        if isinstance(sha, str) and len(sha) >= 7:
            marcas.update((sha, sha[:12], sha[:7]))
    if marcas and any(m in texto for m in marcas):
        cortes = [0] + [m.start() for m in re.finditer(r"(?m)^##\s+", texto)] + [len(texto)]
        pos = min(texto.index(m) for m in marcas if m in texto)
        i = max(j for j, c in enumerate(cortes) if c <= pos)
        bloque = (cortes[i], cortes[i + 1])
        dentro = [m for m in decs if bloque[0] <= m.start() < bloque[1]]
        # La marca en el preámbulo (antes del primer `## `) no identifica
        # ronda: cae a la primera del reporte.
        if i > 0:
            if dentro:
                return contenido(dentro[0]), True
            return None, False
    return contenido(decs[0]), True


def _avisar_pr_al_po(root: str, entry: dict, data: dict) -> str | None:
    """El aviso «PR listo» lo emite registrar-pr, no el PM a mano (dueño 2026-11-13).
    TECNICA-DIRECTA (dueño 2026-11-23): `[encargo]` a los buzones de `politica`
    por rol; sin UI a `tecnica`, con UI a `po` y `tecnica`, sin dato fail-closed.
    AVISOS-CORTOS: un mensaje por buzón que nombra todas las firmas; sin UI el PO
    recibe constancia solo si su buzón no tuvo el encargo. Ningún buzón literal.
    Mismo token que pr_watch (idempotente) para que el barrido no lo duplique.
    FIRMA-CON-CANDADOS-OK: con borrados y sin --candados-ok, el aviso nombra el
    resumen y el comando de firma, y el PM recibe un encargo por (PR, head).
    """
    import messaging.routing as ruteo
    from core.sweep_primitives import linea_aviso_pr  # CORTE-CAPAS-FONDO R3: primitiva baja, antes en barrido
    import worktree.pr_watch as pr_watch
    from worktree.approvals import _ui_de_pr, politica
    import core.roles as roles
    token = f"[pr:{data['pr_repo']}#{data['pr']}@{data['pr_head']}]"
    if pr_watch.already_delivered(Path(root), token):
        return None
    # PREFIRMA-MECANICA (M-92236): el hook completo vive en el módulo prefirma de worktree;
    # M-92237: una sola llamada, antes de escribir a cualquier buzón.
    from worktree import prefirma as _prefirma
    prefirma, envolver = _prefirma.aplicar(root, entry, data)
    if prefirma is None:  # la PR ya volvió al PM desde el hook
        return None
    from worktree import reviewer as _rev
    _rev.disparar_po(root, entry, data, prefirma)  # solo si pasó la prefirma
    reporte = _reporte(entry)
    decisiones, _identificada = _decisiones_entrega(
        reporte, (data.get("commit"), data.get("pr_head")))
    if decisiones and re.fullmatch(r"(?i)ningun[ao]\.?", decisiones):
        decisiones = None
    if entry.get("linea"):
        # T-CONGELA (E4: anuncio parcial con 4 tickets en la línea): el aviso
        # lista TODOS los pedidos de la línea, no solo el que registra.
        pedidos = sorted(d["id"] for d in line_requests(root, entry["linea"]) if d.get("id"))
        alcance = f"(pedidos {', '.join(pedidos)})" if pedidos else f"(pedido {entry['id']},)"
    else:
        alcance = f"(pedido {entry['id']},)"
    ui = _ui_de_pr(root, data["pr"])
    firmas = politica(entry["project"], ui=(ui is not False))
    # Con motivo ya registrado no se pide nada: la autorización es citable.
    borrados = ([] if (data.get("candados_ok") or "").strip()
                else borrados_de_pr(entry["project"], entry.get("base") or "",
                                    data["pr_head"], git))
    texto_candados = (parte_candados(data["pr"], data["pr_head"], borrados)
                      if borrados else None)
    buzones = {"po": roles.po(root), "tecnica": roles.tecnica(root)}
    por_buzon: dict[str, list[str]] = {}
    for firma in firmas:
        por_buzon.setdefault(buzones[firma], []).append(firma)
    mid = None
    # M-92207: la marca, el margen y el texto con prefirma los arma el hook;
    # el registro solo entrega el cuerpo sin envolver.
    for buzon, pedidas in por_buzon.items():
        cuerpo = envolver(linea_aviso_pr, entry, data, firmas=pedidas, reporte=reporte,
                          decisiones=decisiones, atrasada=None, token=token,
                          alcance=alcance, candados=texto_candados)
        enviado = ruteo.enviar(root, "firma", "registrar-pr", cuerpo,
                               ticket=entry["id"], pr=data["pr"], pm=buzon,
                               objeto=f"{data['pr_repo']}#{data['pr']}", head=data["pr_head"])
        if mid is None:
            mid = enviado
    if borrados:
        # CLASE-tecnico enruta al PM del pedido; (objeto, head) deja un solo
        # encargo por PR/head, aunque se re-registre el mismo head.
        ruteo.enviar(root, "tecnico", "registrar-pr",
                     encargo_candados(entry, data, borrados),
                     ticket=entry["id"], pr=data["pr"], pm=entry.get("pm"),
                     objeto=f"{data['pr_repo']}#{data['pr']}", head=data["pr_head"])
    if ui is False:
        # Sin UI el PO no firma ni revisa preview: solo constancia. Etiqueta
        # [aviso] (informativa, no un encargo): [estado] no existe en
        # inbox.ETIQUETAS y send la rechazaría. Si PO y técnica comparten buzón,
        # ese buzón ya recibió el encargo y no recibe una segunda línea.
        _prefirma.aviso_sin_ui(root, data, envolver, alcance, token, por_buzon)
    return mid


def _pr_viejo_cerrado_sin_mergear(entry: dict, viejo: int, repo: str) -> bool:
    """El PR viejo está CLOSED y sin mergear en GitHub (vía `pr_watch.gh`).

    `pull_identity` descarta el estado, así que se lee `pulls/{n}` directo;
    la pertenencia al repo de origin ya la validó `pull_identity`.
    """
    import worktree.pr_watch as pr_watch
    raw = json.loads(pr_watch.gh(entry["project"], "api", f"repos/{repo}/pulls/{viejo}"))
    if not isinstance(raw, dict):
        raise ValueError("respuesta de PR inválida")
    return (raw.get("state") == "closed" and raw.get("merged") is not True
            and not raw.get("merged_at"))


def _pr_registration(entry: dict, data: dict, pr: int, sha: str | None = None,
                     branch: str | None = None, *, require_open: bool = False) -> dict:
    import worktree.pr_watch as pr_watch
    if any(data.get(key) != entry.get(key) for key in
           ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega no corresponde al lanzamiento")
    if data.get("status") != "delivered":
        raise ValueError("solo una entrega pendiente admite registrar PR o preview")
    reemplazo = None
    if "pr" in data and data["pr"] != pr:
        viejo = data["pr"]
        identidad_vieja = pr_watch.pull_identity(entry["project"], viejo)
        if not _pr_viejo_cerrado_sin_mergear(entry, viejo, identidad_vieja["pr_repo"]):
            # RELEVO-PR-SIN-DESCARTE: el mismo head identifica al relevo y exime
            # de cerrar la PR anterior. Sin identidad verificable de la PR nueva
            # se falla cerrado con el mensaje de siempre.
            try:
                mismo_head = (pr_watch.pull_identity(entry["project"], pr)["pr_head"]
                              == identidad_vieja["pr_head"])
            except (ValueError, OSError, KeyError, TypeError, AttributeError, AssertionError):
                mismo_head = False
            if not mismo_head:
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
        raise ValueError(MOTIVO_SHA_REVISADO)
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
                f"{entry['linea']} con `{_contrato.HERRAMIENTA} integrar` y registra el PR por línea con "
                f"`{_contrato.HERRAMIENTA} registrar-pr --linea {entry['linea']}`") from exc
        raise ValueError(f"el head del PR no contiene la entrega; reubícala con {_contrato.HERRAMIENTA} reubicar "
                         "y abre el PR desde la rama del pedido") from exc
    return observed


def _exigir_linea_solo_codigo(root: str, name: str) -> None:
    """LINEA-SOLO-CODIGO: la línea solo trae integrar/sincronizar/revertir.

    Solo mira `--first-parent` (los commits de main entran por el 2º padre;
    `Reintegra` cuenta como integrar).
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
            f"solo con `{_contrato.HERRAMIENTA} integrar` y `{_contrato.HERRAMIENTA} linea sincronizar`, y repite "
            f"`{_contrato.HERRAMIENTA} registrar-pr --linea {name} --pr <n> --sha <nuevo-head>`")
    remedio = (f"Descarta la línea con `{_contrato.HERRAMIENTA} linea descartar {root} "
               f"--linea {name} --motivo \"<motivo>\"`, vuelve a abrirla e integra solo con "
               f"`{_contrato.HERRAMIENTA} integrar` y "
               f"`{_contrato.HERRAMIENTA} linea sincronizar`, y repite "
               f"`{_contrato.HERRAMIENTA} registrar-pr --linea {name} --pr <n> --sha <nuevo-head>`")
    for row in git(project, "log", "--first-parent", "--format=%H %s", f"{base}..{head}").splitlines():
        sha, _, subject = row.partition(" ")
        if subject.startswith(("Integra ", "Reintegra ", "Sincroniza ", "Revierte integra ")):
            continue
        raise ValueError(
            f"la línea {name} trae un commit directo {sha[:12]} («{subject}»): solo se admite "
            f"`Integra ... en {ln['branch']}`, `Sincroniza {ln['branch']} con main ...` o "
            f"`Revierte integra ...`. {remedio}")


def _rechazo_congela(entry: dict, project: str, main: str, head: str) -> str | None:
    """Congelamiento declarado que el diff `main...head` rompería, o None (CONGELA-EN-CODIGO).

    Misma semántica que `congela._congelado` en `lanzar`; exentos el dueño y
    quien libera. Sin gestión o ticket no hay nada que congelar.
    """
    g = entry.get("gestion") or ""
    t = entry.get("ticket") or ""
    if not g or not t:
        return None
    try:
        # Tres puntos: el diff es contra el merge-base, no contra la punta de
        # main. Así lo que main avanzó después de que la PR bifurcara no se
        # cuenta como revertido por la PR (falso congelamiento).
        archivos = {l for l in git(project, "diff", "--name-only", "--no-renames",
                                   f"{main}...{head}").splitlines() if l.strip()}
    except ValueError:
        return None
    return _congelado(g, archivos, t)


def _cambia_matriz_harness(project: str, base: str, head: str) -> bool:
    """El diff `base...head` toca el puerto o un adapter: corre la matriz D-41.

    Tres puntos: diff contra el merge-base (M-2596). FILES-NO-JUEZ: ya no se exige
    declarar `adapters/*/harness` en el ticket; lo juzga la matriz.
    """
    cambios = git(project, "diff", "--name-only", f"{base}...{head}").splitlines()
    return any(es_de_adapter(r) for r in cambios)


_TABLA_LEGADO = Path(__file__).with_name("tabla_legado_destino.json")


def _tabla_borra_python() -> dict:
    """Tabla «legado → destino» como dato (PLAN §2.2), no como código.

    El mismo JSON lo consumirá `relay-pedido` (RUST-60/68) sin retraducirlo.
    """
    return json.loads(_TABLA_LEGADO.read_text(encoding="utf-8"))


def _puente_declarado(entry: dict) -> bool:
    """`queda como puente: <motivo>` en el ticket exime del borrado en esa PR."""
    ruta = _ruta_ticket(entry)
    if ruta is None:
        return False
    try:
        texto = ruta.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return False
    return bool(re.search(r"(?mi)^\s*[-*]?\s*queda como puente:\s*\S", texto))


def _exigir_borra_python(entry: dict, project: str, main: str, head: str,
                         archivos: list[str], tabla: dict | None = None) -> None:
    """BORRA-PYTHON: tocar un legado obliga a borrar su Python y sus tests.

    Mismo chokepoint que frontera y rojo-sin-fix. Solo mira filas sin
    `excepcion` (ticket dueño vivo) ni `quedan` (adapters/JS/sh). El mensaje
    nombra las rutas exactas que faltan borrar, o la declaración de puente.
    """
    tabla = _tabla_borra_python() if tabla is None else tabla
    tocados = set(archivos)
    filas = [f for f in tabla.get("filas", [])
             if not f.get("excepcion") and not f.get("quedan")
             and (f["legado"] in tocados
                  or any(a.startswith(f["legado"].rstrip("/") + "/") for a in tocados))]
    if not filas or _puente_declarado(entry):
        return
    borrados = {l for l in git(project, "diff", "--diff-filter=D", "--name-only",
                               "--no-renames", f"{main}...{head}").splitlines() if l.strip()}
    faltan = [p for f in filas for p in f.get("borrar", []) if p not in borrados]
    if faltan:
        raise ValueError(
            f"registrar-pr no registra: toca el legado "
            f"{', '.join(sorted(f['legado'] for f in filas))} sin borrar su Python; "
            f"borra en esta PR {', '.join(dict.fromkeys(faltan))} "
            f"o declara `queda como puente: <motivo>` en el ticket; no se corre el gate")


def arbol_a_registrar(project: str, main: str, head: str, al_dia: bool | None = None) -> str | None:
    """Árbol que probará el merge: el del head si está al día; si no, el de su fusión con main.

    `al_dia` es el `_ancestor(main, head)` que el llamador ya calculó; sin él se pregunta.
    """
    try:
        if _ancestor(project, main, head) if al_dia is None else al_dia:
            return git(project, "rev-parse", f"{head}^{{tree}}")
        return git(project, "merge-tree", "--write-tree", "--no-messages", main, head).splitlines()[0].strip()
    except ValueError:  # conflicto o ref ausente: no hay árbol, decide el worker
        return None


def register_pr(root: str, request_id: str, pr: int, sha: str, *, via_linea: bool = False,
                 sin_rojo: str | None = None, candados_ok: str | None = None, estado_ok: str | None = None,
                 regate: str | None = None) -> dict:
    # `regate` se acepta por compatibilidad de la CLI; sin suite en el registro no tiene efecto.
    import messaging.mailbox as inbox
    import worktree.deploy as despliegue
    import worktree.pr_watch as pr_watch, board.status as status, board.pr_close as cierre_pr
    # GATE-FUERA-CANDADO: el gate (suite de minutos), la observación del PR y el
    # cupo (red: gh) corren FUERA del candado; retenerlo aquí frenaba todo el
    # sistema (194 lanzadores en espera). Dentro solo se revalida y se escribe.
    entry = _entry(root, request_id)
    if entry.get("linea") and not via_linea:
        raise ValueError(
            f"el pedido {request_id} está en la línea {entry['linea']}: no se registra PR por pedido; "
            f"el PM integra y abre un solo PR por línea: {_contrato.INTERPRETE} {_contrato.HERRAMIENTA} "
            f"registrar-pr {root} --linea {entry['linea']} --pr {pr} --sha {sha}")
    if via_linea and entry.get("linea"):
        _exigir_linea_solo_codigo(root, entry["linea"])
    path = receipt(root, request_id)
    data = json.loads(path.read_text())
    # LOTE-CHICOS: una PR de lote no se registra antes de que el barrido vea
    # 5 pedidos, 300 líneas, 45 min o el pedido del PM; la reintenta el barrido.
    from worktree import batch as _lote  # tardío: batch importa registro bajo demanda
    _lote.exigir_listo(root, entry, data.get("linea") or entry.get("linea") or "")
    ajenos = [i for i in _pedidos_de_pr(root, pr) if i != request_id
              and (entry.get("linea") is None or _entry(root, i).get("linea") != entry.get("linea"))]
    if ajenos:
        # 2026-11-17 (M-49): MULTI-01 y MULTI-02 registraron el PR 121 y mergear quedó trabado.
        raise ValueError(f"PR #{pr} ya lo registra el pedido {ajenos[0]}; descarta uno de los dos "
                         "o junta los pedidos en una línea")
    from worktree import open_pr as _abrir_pr
    if not entry.get("linea"):
        _abrir_pr.exigir_unica(root, request_id, sha, pr_watch.pulls(entry["project"], pr_watch.origin_name(git(entry["project"], "config", "--get", "remote.origin.url").strip()))[1], propia=pr)
    observado = _pr_registration(entry, data, pr, sha)
    # REGISTRO-EXIGE-PARTES (opción A): el título dispara la exigencia, nunca
    # decide el cierre. `pull_identity` ya garantiza un título de texto.
    ticket = entry.get("ticket")
    calificativo = cierre_pr.declara_parte(observado.get("pr_title"), ticket) if ticket else None
    if calificativo is not None and len(status.partes(entry["gestion"], ticket)) < 2:
        raise ValueError(
            f"registrar-pr no registra el PR #{pr}: el título declara una parte "
            f"(«{calificativo}») y el ticket {ticket} no tiene ## Partes; "
            "agrega ## Partes al ticket con una viñeta por parte "
            "(references/file-mode.md) o quita el calificativo del título; "
            "no se corre el gate")
    # El título se consume aquí: no se persiste en el recibo para no cambiar
    # la forma fijada por otros tests.
    observado.pop("pr_title", None)
    # SYNC-SOLO-CONFLICTO: un head atrasado con fusión limpia se registra tal
    # cual (mergear lo integra por `sin-solapamiento`); solo el conflicto
    # rechaza, en segundos y sin gate. Sincronizar sin conflicto creaba un
    # head nuevo y un gate de más por cada merge ajeno.
    git(entry["project"], "fetch", "origin", refmain.NOMBRE)
    _traer_revision(entry["project"], pr, observado["pr_head"])
    main = git(entry["project"], "rev-parse", refmain.REF)
    cambia_matriz_harness = _cambia_matriz_harness(entry["project"], main, observado["pr_head"])
    via = f"--linea {entry['linea']}" if entry.get("linea") else f"--pedido {request_id}"
    # CONGELA-EN-CODIGO: la PR cuyo diff toque una ruta congelada se rechaza
    # aquí, antes del gate, citando la decisión; exentos el dueño y el que
    # la libera.
    rechazo_congela = _rechazo_congela(entry, entry["project"], main, observado["pr_head"])
    if rechazo_congela is not None:
        raise ValueError(f"registrar-pr no registra el PR #{pr}: {rechazo_congela}; "
                         "espera a que caduque el congelamiento o pide al PO que lo libere; no se corre el gate")
    # FILES-NO-JUEZ (dueño 2026-11-26): `## Files` ya no juzga la PR; el recibo
    # lista los archivos del diff para que el PM vea el alcance real.
    observado["archivos_diff"] = sorted(
        l for l in git(entry["project"], "diff", "--name-only", "--no-renames",
                       f"{main}...{observado['pr_head']}").splitlines() if l.strip())
    # ADAPTERS-EQUILIBRIO: la compuerta D-41 del merge corre antes del gate,
    # sobre el diff de la PR.
    if cambia_matriz_harness:
        from worktree.close import _exigir_capacidades_harness
        _exigir_capacidades_harness(entry["project"], main, observado["pr_head"])
    # FRONTERA-OK-REGISTRO: el OK del dueño entra solo por --candados-ok. El
    # mismo chokepoint de mergear deja el motivo (y su firma) en el recibo; se
    # recarga `data` para que la fase 2 no lo tome por un cambio durante el gate.
    if (candados_ok or "").strip():
        from worktree.approvals import _registrar_candados_ok
        _registrar_candados_ok(root, request_id, candados_ok, sha=observado["pr_head"])
        data = json.loads(path.read_text())
    if (estado_ok or "").strip():  # ESTADO-SIN-RETROCESO: ack firmado
        status.registrar_ack(root, request_id, "estado_ok", estado_ok)
        data = json.loads(path.read_text())
    # FRONTERA-UNICA: rechaza antes del gate, diciendo regla, archivo y capa destino.
    _exigir_frontera(entry["project"], main, observado["pr_head"], candados_ok)
    # BORRA-PYTHON: mismo chokepoint; dato de la tabla, no lógica en el gate.
    _exigir_borra_python(entry, entry["project"], main, observado["pr_head"],
                         observado["archivos_diff"])
    al_dia = _ancestor(entry["project"], main, observado["pr_head"])
    if not al_dia:
        limpia, _, archivos = _previa_fusion(entry["project"], main, observado["pr_head"])
        if not limpia:
            lista = ", ".join(archivos) if archivos else "sin archivos listados"
            raise ValueError(
                f"registrar-pr no registra el PR #{pr}: atrasa origin/main con conflicto "
                f"en ({lista}). Resuélvelo en la línea y repite con `{_contrato.HERRAMIENTA} "
                f"registrar-pr {root} {via} --pr {pr} --sha <nuevo-head>`; no se corre el gate")
    # HERENCIA-SIN-ROJO: el motor no pasa `--sin-rojo` al re-registrar; el
    # recibo trae la excepción ya validada sobre el head que se reubicó. El
    # `--sin-rojo` explícito siempre gana.
    sin_rojo = sin_rojo if (sin_rojo or "").strip() else sin_rojo_vigente(
        entry["project"], data, main, observado["pr_head"])
    # ROJO-UNA-VEZ: el rojo-sin-fix se evalúa una vez por head y queda en el
    # recibo (`rojo.head`); un re-registro del mismo head no lo pide otra vez.
    previo = data.get("rojo")
    if (isinstance(previo, dict) and previo.get("head") == observado["pr_head"]
            and not data.get("sin_rojo") and not (sin_rojo or "").strip()):
        excepcion = None
    else:
        try:
            excepcion = _rojo_sin_fix(entry["project"], main, observado["pr_head"],
                                      ticket=entry.get("ticket"), pr=pr, sin_rojo=sin_rojo)
        except ValueError as exc:
            raise ValueError(f"registrar-pr no registra el PR #{pr}: {exc} Repite con "
                             f"`{_contrato.HERRAMIENTA} registrar-pr {root} {via} --pr {pr} --sha <nuevo-head>`") from exc
    # ESTADO-SIN-RETROCESO: el freno es una derivación de STATUS, sin suite.
    resultado, nota = status.frenar(entry["project"], observado["pr_head"], root, main, estado_ok)
    if resultado != "ok":
        raise ValueError(f"registrar-pr no registra el PR #{pr}: {nota}")
    # REGISTRO-SIN-SUITE: no corre ninguna suite ni encola nada. La completa la
    # corre solo `mergear`, sobre el árbol fusionado que va a empujar.
    reciente = pr_watch.pull_identity(entry["project"], pr)
    return completar(root, request_id, pr=pr, observado=observado, data=data,
                     reciente=reciente, base=main,
                     cupo=despliegue.cupo(entry["project"]),
                     cambia_matriz=cambia_matriz_harness, excepcion=excepcion)


_CAMPOS_GATEADOS = ("pr", "pr_head", "commit", "sha")


def completar(root: str, request_id: str, *, pr: int, observado: dict, data: dict,
                reciente: dict, base: str | None, cupo, cambia_matriz: bool,
                excepcion: str | None = None) -> dict:
    """Fase 2 de registrar-pr: valida y deja la escritura al único punto.

    La llama `register_pr` (vía rápida con caché) y el worker de la cola
    (tras gate verde). Revalida entrega/head/otro registro; cualquier cambio
    rechaza sin registrar. `transicionar` vuelve a releer bajo el candado.
    """
    import worktree.deploy as despliegue
    actual = _entry(root, request_id)
    vigente = json.loads(receipt(root, request_id).read_text())
    if any(vigente.get(key) != actual.get(key) for key in
           ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega ya no corresponde al lanzamiento; revisa y repite "
                         "registrar-pr; no se registra")
    if vigente.get("status") != "delivered":
        raise ValueError(f"el pedido cambió de estado durante el gate (ahora {vigente.get('status')}); "
                         "revisa y repite registrar-pr; no se registra")
    # HEAD-CAMBIO-REENCOLA: solo invalidan la foto los campos que cambian lo
    # gateado; una firma, marca o excepción ajena escrita durante el gate no.
    if any(vigente.get(k) != data.get(k) for k in _CAMPOS_GATEADOS):
        raise ValueError("el pedido cambió durante el gate; revisa y repite "
                         "registrar-pr; no se registra")
    ajenos = [i for i in _pedidos_de_pr(root, pr) if i != request_id
              and (actual.get("linea") is None or _entry(root, i).get("linea") != actual.get("linea"))]
    if ajenos:
        raise ValueError(f"PR #{pr} ya lo registra el pedido {ajenos[0]}; descarta uno de los dos "
                         "o junta los pedidos en una línea; no se registra")
    if reciente["pr_head"] != observado["pr_head"]:
        raise ValueError(f"el head del PR #{pr} cambió durante el gate (gateado {observado['pr_head'][:12]}, "
                         f"ahora {reciente['pr_head'][:12]}); revisa el nuevo head y repite registrar-pr; no se registra")
    cambios = dict(observado)
    if cambia_matriz:
        cambios["harness_matrix_gate"] = True
    if excepcion is not None:
        cambios["sin_rojo"] = excepcion
    else:
        cambios["rojo"] = {"base": base, "head": observado["pr_head"]}
    cambios["preview_current"] = bool(vigente.get("preview") and vigente["preview"].get("sha") == observado["pr_head"])
    cambios["cupo_despliegues"] = cupo
    vigente = transicionar(root, request_id, _esperado=vigente, **cambios)
    texto = despliegue.aviso(vigente["cupo_despliegues"])
    if texto:
        print(texto, file=sys.stderr)
    mid = _avisar_pr_al_po(root, actual, vigente)
    if mid:
        print(f"aviso «PR listo» a firmas: {mid}", file=sys.stderr)
    # MERGE-AL-REGISTRAR: si la firma llegó antes del registro, nadie volvía a
    # evaluar la política. Aquí, tras el gate verde, se cierra ese orden.
    # `avisar=False`: el aviso «PR listo» ya se mandó arriba, un fallo del merge
    # no debe duplicarlo. El resultado queda registrado por stderr.
    from worktree.approvals import merge_si_cumple
    merge_auto = merge_si_cumple(root, pr, avisar=False)
    if merge_auto:
        print(f"merge automático al registrar: {merge_auto['estado']}", file=sys.stderr)
    return vigente


def _preview_pr(entry, data, pr, pr_branch, *, require_open=False):
    if "pr" not in data:
        raise ValueError("el PM debe registrar-pr antes del preview")
    number = data["pr"] if pr is None else pr
    observed = _pr_registration(entry, data, number, branch=pr_branch, require_open=require_open)
    if data.get("pr_head", observed["pr_head"]) != observed["pr_head"]:
        raise ValueError("el head del PR cambió; el PM debe registrar-pr tras revisarlo")
    return observed


_pedidos_de_pr = pedidos_de_pr  # CORTE-CAPAS-MAILBOX: única definición, en core.records


def head_de_pr(root: str, pr: int) -> str | None:
    """Único lector de «el head a mergear de la PR N» (MERGE-HEAD-DE-LA-PR).

    Lee el `pr_head` de los recibos `delivered` de la PR. Sin ninguno, devuelve
    None (firma anterior al registro o recibo legado): la conducta de hoy se
    mantiene. Con todos iguales, devuelve ese head. Dos heads distintos, o un
    pedido sin `pr_head` junto a otro con él, fallan cerrado: nunca se mergea
    sobre un sha que no sea el registrado.
    """
    pedidos = _pedidos_de_pr(root, pr)
    heads = [json.loads(receipt(root, pedido).read_text(encoding="utf-8")).get("pr_head")
             for pedido in pedidos]
    registrados = {h for h in heads if h}
    if not registrados:
        return None
    if len(registrados) != 1 or None in heads:
        raise ValueError(
            f"PR #{pr}: los pedidos registran heads distintos "
            f"({', '.join(sorted(registrados))}); repite registrar-pr")
    return registrados.pop()


def _pedido_de_pr(root: str, pr: int) -> str:
    found = _pedidos_de_pr(root, pr)
    if len(found) != 1:
        raise ValueError(f"PR #{pr}: {len(found)} entregas pendientes lo registran; usa --pedido")
    return found[0]
