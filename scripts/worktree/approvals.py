"""Registro único de firmas que autorizan integrar un head exacto.

Bridge (RUST-61, config en Rust en RUST-93B1): las decisiones y la config
viven en el binario; aquí se reúnen recibos, filas y sesiones y se aplican
los efectos. Queue, mailbox y git siguen del lado del llamador.
"""
from __future__ import annotations

from core import main as refmain
from datetime import datetime
import fcntl
import fnmatch
import json
import os
from pathlib import Path
import re
import sys
import time
import messaging.routing as ruteo  # BLOQUEADOR RUST-93B2-HUBS: solo lo usa
# `alarma_infra_interrumpida`; el nativo `relay-request::alarmas` la porta pero
# no tiene op puente (`merge.alarma` es solo el rojo con atribución).

_SHA = re.compile(r"^[0-9a-f]{40}$")
# `preview: si` en la cabecera del ticket (con o sin negrita), única forma de
# pedir UI cuando el proyecto declaró `ui = false`.
_TICKET_PREVIEW = re.compile(
    r"^(?:preview[ \t]*:|\*\*preview:[ \t]*\*\*|\*\*preview\*\*[ \t]*:)[ \t]*si[ \t]*$",
    re.IGNORECASE)
MSJ_SIN_ROJO_CON_PEDIDO = ("--sin-rojo solo vale en el retoque del PO (mergear --pr sin pedido registrado); "
                           "en el camino registrado el gate ya corrió en registrar-pr")


def _buzones(base: str | os.PathLike | None) -> dict[str, str]:
    """Buzones por rol vigente; la config la lee el binario (RUST-93B1)."""
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "worktree.buzones",
        "base": "" if base is None else str(base)})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])
    return dict(respuesta.get("buzones") or {})


def politica(project: str, ui: bool = True) -> list[str]:
    """La única regla de firmas: con UI las de `merge_autoriza`, sin UI `tecnica`."""
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.policy", "ui": bool(ui), "project": project})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])
    return list(respuesta["roles"])


def _ticket_pide_preview(root: str, datos: dict) -> bool:
    """¿El ticket del pedido declara `preview: si` en su cabecera?

    Misma convención que `focus._cabecera_ticket`: se salta el título y se
    corta en la primera línea vacía o de sección. Sin ticket legible, no pide.
    """
    from worktree.state import _ruta_ticket
    gestion = datos.get("gestion") or str(Path(root).parent)
    ruta = _ruta_ticket({**datos, "gestion": gestion})
    if ruta is None or not ruta.is_file():
        return False
    texto = ruta.read_text(encoding="utf-8").lstrip()
    if texto.startswith("# "):
        texto = texto.partition("\n")[2].lstrip()
    for linea in texto.splitlines():
        if not linea.strip() or linea.startswith(("#", "```", "~~~")):
            break
        if _TICKET_PREVIEW.fullmatch(linea.strip()):
            return True
    return False


def _ui_en_diff(globs, datos) -> bool:
    """¿Algún archivo de `base...pr_head` calza con un glob declarado?

    PREVIEW-SOLO-UI: `ui = ["app/**"]` define «frontend» por el diff de la PR,
    con rutas relativas al repo. Sin head o sin git se decide fail closed.
    """
    from worktree.state import git
    head = datos.get("pr_head")
    if not head:
        return True
    base = datos.get("base") or refmain.REMOTO
    try:
        salida = git(datos.get("project") or "", "diff", "--name-only",
                     f"{base}...{head}")
    except (ValueError, OSError):
        return True
    rutas = [linea.strip() for linea in salida.splitlines() if linea.strip()]
    return any(fnmatch.fnmatch(ruta, globo) for globo in globs for ruta in rutas)


def _ui_de_recibo(root, datos, contrato) -> bool | None:
    """Único predicado de UI sobre un recibo; None si ese recibo no decide."""
    proyecto = datos.get("project")
    declarado = contrato.ui(proyecto) if proyecto else None
    pide = _ticket_pide_preview(root, datos)
    globs = _ui_en_diff(declarado, datos) if isinstance(declarado, list) else None
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.ui", "pr": datos.get("pr") or 0,
        "declarado": ("falso" if declarado is False
                      else "lista" if isinstance(declarado, list) else "otro"),
        "recibos": [{"pr": datos.get("pr"),
                     "tiene_preview": "preview" in datos,
                     "preview": bool(datos.get("preview")),
                     "pide_preview": pide, "globs": globs}]})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])
    return respuesta.get("ui")


def ui_de_pr(root: str, pr: int, *, datos: dict | None = None) -> bool | None:
    """Única regla de UI de una PR: la usan firmas, merge y avisos.

    None si no hay entrega registrada que lo diga. `datos` permite pasar el
    recibo ya leído (la puerta de merge lo tiene en la mano) sin reabrirlo ni
    duplicar el predicado. La declaración del proyecto la resuelve `contrato`
    desde origin/main; con `ui = false` no hay UI salvo `preview: si` en el
    ticket, con globs manda el diff y con `ui = true` o sin declarar rige el
    recibo como siempre (fail closed). `--sin-preview` sigue siendo la clave
    vacía del recibo, redundante ya en los proyectos sin UI.
    """
    from core import receipt_contract as contrato
    from worktree.state import receipt
    from worktree.register import _pedidos_de_pr
    if datos is not None:
        return _ui_de_recibo(root, datos, contrato) is True
    encontrado = False
    for pedido in _pedidos_de_pr(root, pr):
        ruta = receipt(root, pedido)
        if not ruta.is_file():
            continue
        try:
            leido = json.loads(ruta.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if leido.get("pr") != pr:
            continue
        encontrado = True
        ui = _ui_de_recibo(root, leido, contrato)
        if ui is not None:
            return ui
    return False if encontrado else None


# Alias privado: el nombre público es `ui_de_pr`; los llamadores viejos siguen
# pasando por la misma función, no por una segunda copia del predicado.
_ui_de_pr = ui_de_pr


def prefirma_de_pr(root: str, entry: dict, data: dict, *, base: str | None = None) -> dict:
    """Resuelve proyecto/base/head/commits del recibo y corre la prefirma.

    La firma es la dueña de decidir qué se revisa antes de avisar: la base es
    la main que `registrar-pr` ya resolvió (o la del lanzamiento), el head es
    el `pr_head` registrado y los commits son los de la entrega. Sin repo o
    sin refs reales (dobles de test) no se inventa ni hallazgo ni «ok» vacío.
    """
    from worktree import prefirma

    vacio = {"ok": True, "detalles": [], "devoluciones": [], "avisos": []}
    project = entry.get("project") or data.get("project")
    head = data.get("pr_head") or data.get("commit")
    # PREFIRMA-BASE-MAIN: lo que se firma es lo que la PR le hace a main. La
    # base del recibo de un retry es el head de la ronda anterior, y medir
    # contra ella confunde lo que la ronda devuelve a main (filas de capas
    # repuestas, código restaurado) con algo nuevo. `base...head` usa el
    # merge-base, así que basta con nombrar a origin/main cuando existe.
    if not base and project and os.path.exists(os.path.join(project, ".git")):
        base = refmain.sha(project) or None
    base = base or data.get("base") or entry.get("base")
    # Sin repo real (doble de test) no hay diff que medir: no se inventa ni un
    # hallazgo ni un «prefirma: ok» con cero detalles.
    if not project or not head or not base or not os.path.exists(os.path.join(project, ".git")):
        return vacio
    commits = [data["commit"]] if data.get("commit") else [head]
    return prefirma.chequear(project, base, head, commits=commits)


def _motivo_pendiente(project: str, root: str, pr: int, sha: str, ui: bool) -> str | None:
    """None si están todas las firmas exigidas; si no, la primera línea del error de `exigir`."""
    _, motivo = _juzgar(project, root, pr, sha, ui)
    if motivo is None:
        return None
    return (motivo.strip().splitlines() or ["política sin cumplir"])[0]


def _cumple(project: str, root: str, pr: int, sha: str, ui: bool) -> bool:
    """¿Están todas las firmas exigidas? Sin efectos ni salida."""
    return _motivo_pendiente(project, root, pr, sha, ui) is None


def _filas_de_pr(project: str, pr: int) -> list:
    """Todas las filas de firmas de la PR (cualquier rol y sha)."""
    from core.config import raiz_gestion
    ruta = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    if not ruta.is_file():
        return []
    filas = []
    for linea in ruta.read_text(encoding="utf-8").splitlines():
        try:
            fila = json.loads(linea)
        except json.JSONDecodeError:
            continue
        if isinstance(fila, dict) and fila.get("pr") == pr:
            filas.append(fila)
    return filas


def _recibos_de_pr(root: str, pr: int):
    """(pedido, datos) de los recibos de la PR; `{}` si no se pueden leer."""
    from worktree.state import receipt
    from worktree.register import _pedidos_de_pr
    for pedido in _pedidos_de_pr(root, pr):
        try:
            yield pedido, json.loads(receipt(root, pedido).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            yield pedido, {}


def _recibos_json(root: str, pr: int) -> list:
    """Los recibos de la PR como JSON para el binario."""
    return [{"id": pedido, "commit": datos.get("commit"),
             "revision": datos.get("revision") if isinstance(datos.get("revision"), dict) else None}
            for pedido, datos in _recibos_de_pr(root, pr)]


def frenos_del_pm(root: str, pr: int) -> list[str]:
    """Frenos del PM: `devuelve` vigente sobre el commit entregado."""
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.review_brakes", "recibos": _recibos_json(root, pr)})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])
    return list(respuesta.get("frenos") or [])


def _sign_payload(project: str, root: str, pr: int, sha: str,
                  ui: bool | None) -> dict:
    """Carga útil de `request.sign`: recibos, filas y sesiones, sin decidir."""
    from worktree.register import head_de_pr
    if ui is None:
        ui = _ui_de_pr(root, pr) is not False
    from gate import merge_row as fila_merge
    filas = _filas_de_pr(project, pr)
    misma = {}
    for fila in filas:
        origen = fila.get("sha")
        if (origen != sha and isinstance(origen, str) and _SHA.fullmatch(origen)):
            misma.setdefault(
                origen, bool(fila_merge.misma_fusion(project, origen, sha)))
    todos = _buzones(root)
    buzones = {rol: todos[rol] for rol in ("po", "tecnica")}
    sesiones = {}
    for buzon in set(buzones.values()):
        sesion = _sesion_de_buzon(root, buzon)
        sesiones[buzon] = ({"harness": sesion[0], "sesion": sesion[1]}
                           if sesion is not None else None)
    return {
        "op": "request.sign", "pr": pr, "sha": sha, "root": root,
        "registrado": head_de_pr(root, pr), "ui": ui,
        "project": project,
        "frenos": frenos_del_pm(root, pr),
        "filas": filas, "misma": misma,
        "sesion_por_buzon": sesiones}


def _juzgar(project: str, root: str, pr: int, sha: str,
            ui: bool | None) -> tuple:
    """(firmas, None) o (None, receta): `exigir` sin efectos ni salida."""
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", _sign_payload(project, root, pr, sha, ui))
    if respuesta.get("error"):
        return None, respuesta["error"]
    return respuesta["firmas"], None


SIN_RESULTADOS = "sin-resultados"  # JUnit ausente/inválido/vacío: infra, no veredicto


def sin_resultados(pedido: dict | None, causa: str = "") -> bool:
    """Detecta el detalle del gate sin JUnit sin confundir un rojo con conteo."""
    fila = pedido or {}
    texto = f"{fila.get('motivo') or ''} {fila.get('detalle') or ''} {causa or ''}"
    return SIN_RESULTADOS in texto or "sin resultados:" in texto


def _clave_reintento(pedido: dict) -> tuple:
    """(pr, head, main): clave del reintento único de infraestructura."""
    return (pedido.get("pr"), pedido.get("head") or pedido.get("sha"),
            pedido.get("main_sha") or pedido.get("gate_base") or "")


def reintentar(gestion: str, pedido: dict) -> dict | None:
    """Un `interrumpido` vuelve a la fila una vez por (pr, head, main); agotado, None."""
    import gate.queue as gate_cola
    if not pedido or pedido.get("estado") != "interrumpido": return None
    if pedido.get("reencolado"): return None  # ya es el reintento: sin bucle
    clave = _clave_reintento(pedido)
    creado = []
    def cambio(pedidos):
        if any(p.get("id") != pedido["id"] and _clave_reintento(p) == clave for p in pedidos):
            return []
        seq = max([p.get("seq", 0) for p in pedidos] + [0]) + 1
        nuevo = {k: v for k, v in pedido.items() if k not in ("id", "seq", "estado", "inicio_ts", "inicio", "dueno", "drenador", "fin", "espera_s", "avisado_tope", "motivo", "detalle", "veredicto")}
        nuevo.update(id=f"G-{seq}", seq=seq, estado="encolado", encolado_ts=time.time(),
                     encolado=datetime.now().astimezone().isoformat(timespec="seconds"),
                     reintentos=pedido.get("reintentos", 0) + 1,
                     reencolado_de=pedido.get("id"), reencolado=True, main_sha=clave[2])
        pedidos.append(nuevo); creado.append(dict(nuevo))
        return [nuevo["id"]]
    gate_cola.actualizar(gestion, cambio)
    return creado[0] if creado else None


def alarma_infra_interrumpida(root: str, pedido: dict, causa: str) -> str | None:
    """Sin resultados por infra: aviso único al PO, sin firma ni devolución al PM.

    BLOQUEADOR RUST-93B2-HUBS (no reubicable): `ruteo.hecho_merge` +
    `hecho_enviado` + `enviar` no tienen op puente. El nativo
    `relay-request::alarmas::alarma_infra_interrumpida` existe pero sin op
    (puente.rs solo expone `merge.alarma`/`gate.veredicto_merge`/
    `cola.reencolar_espera`); `merge.alarma` → `alarma_merge_rojo` solo cubre
    el rojo con atribución (texto, clave y obligaciones distintos) y PROHIBIDO
    crear ops nuevas. Viva: la llama `gate/queue_exec.py::_avisar`.
    """
    datos = pedido or {}
    pr = datos.get("pr")
    head = datos.get("head") or datos.get("sha") or "head sin fijar"
    primera = (str(causa or "").strip().splitlines() or ["sin causa"])[0]
    clave = ruteo.hecho_merge(pr, head, "interrumpido")
    if ruteo.hecho_enviado(root, clave["hecho"], clave["objeto"], clave["head"]):
        return None
    texto = (f"[aviso] interrumpido por infraestructura, reintentado: {primera}; "
             "sin firma ni devolución al PM")
    ruteo.enviar(root, "bloqueo", "gate-cola", texto, pr=pr,
                 ticket=datos.get("id"), **clave)
    return texto


def alarma_merge_rojo(root: str, pedido: dict, estado: str, detalle: str | None) -> str | None:
    """Un merge rojo avisa una vez por hecho: atribución, espera y ruteo en Rust (EVENTOS-T1c)."""
    from core import rust_puente
    r = rust_puente.llamar("motor", {"op": "merge.alarma", "root": root, "fila": dict(pedido or {}),
                                     "estado": estado, "detalle": detalle or "",
                                     "tool": str(Path(__file__).resolve().parents[2])})
    if r.get("error"): raise RuntimeError(r["error"])
    return r.get("texto")


def candados_ok_vigente(root: str, pr: int, explicito: str | None = None,
                        head: str | None = None) -> str | None:
    """Autorización de candados vigente: la explícita, o la registrada sobre el head.

    Único lector del `candados_ok` de un recibo. Sin `explicito`, hereda el
    motivo registrado solo si el recibo trae `candados_ok_head` y coincide con
    `head` (o, sin head, con el `pr_head` vigente del recibo). Recibo previo al
    fix, sin ese campo: no hereda (fail-closed).

    Bridge: la decisión vive en el binario (`request.candados`).
    """
    from worktree.state import receipt
    from worktree.register import _pedidos_de_pr
    recibos = []
    for pedido in _pedidos_de_pr(root, pr):
        try:
            datos = json.loads(receipt(root, pedido).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        recibos.append(datos)
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.candados", "pr": pr, "explicito": explicito,
        "head": head, "recibos": recibos})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])
    return respuesta.get("motivo")


def encolar_merge(entry: dict, *, root: str, candados_ok: str | None,
                  head: str, pr: int, linea: str | None = None,
                  request_id: str | None = None, merge_auto: bool = True,
                  sin_rojo: str | None = None) -> dict:
    """MERGE-EN-COLA: encola el merge y vuelve al tiro (`merge-encolado`).

    Origen línea o request_id,
    `head=sha`, `candados_ok` y `merge_auto=True`. El worker lo completa con
    `continuar_merge`, con turno; quien encola no corre ninguna suite.
    """
    import gate.queue as gate_cola
    from worktree.state import clase_del_pedido
    candados_ok = candados_ok_vigente(root, pr, candados_ok, head)
    from worktree.merge_precheck import rechazo  # PRECHECK: antes de la fila, no en el worker
    if r := rechazo(entry, root, pr, head, candados_ok, merge_auto, linea=linea):
        return r
    pedido = gate_cola.encolar(
        entry["project"], sha=head, tipo="merge",
        ticket=entry.get("ticket"), pr=pr,
        clase=clase_del_pedido(entry), quien=entry.get("pm"),
        etapa="merge", root=root, db_path="",
        candados_ok=candados_ok, merge_auto=merge_auto, sin_rojo=sin_rojo,
        head=head,
        origen={"linea": linea, "pr": pr} if linea is not None
        else {"request_id": request_id, "pr": pr})
    return {"estado": "merge-encolado", "gate_pedido": pedido["id"]}


def _sesion_firma(root: str) -> tuple | None:
    """(buzon, harness, sesion) que firma este proceso, verificados.

    Pregunta la sesión al puerto y la coteja con el registro único; falla
    cerrado donde el registro conoce al buzón. Sin registro para el buzón
    no hay nada que verificar: devuelve None (legado).
    """
    import harness as puerto
    buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    verificada = puerto.sesion_registrada(root, buzon)
    if verificada is None:
        return None
    return (buzon, verificada[0], verificada[1])


_SUFIJOS_RECIBO = (".json.discarded", ".json.blocked", ".claim", ".json", ".delivery")
_TERMINALES_RECIBO = ("closed", "descartado")


def _proyectar_cambios(root: str, request_id: str, cambios: dict) -> dict:
    """Proyecta `cambios` (sin estado) en el recibo vía `request transition`.

    Reemplazo exacto de `messaging.store.proyectar_recibo(root, pid, **cambios)`
    para este único sitio: mismo payload que `store._cuerpo_recibo`, mismos
    resguardos del caso sin estado (terminal/sin-estado, también los aplica el
    nativo `recibo_escritor::aplicar`, sin op puente) y mismo candado de cola
    (`core.paths`, como `store.launch_lock_unico`). Sin `status` en cambios:
    el estado viaja en `a`, no en los datos.
    """
    if "status" in cambios:
        raise ValueError("proyectar_recibo: the state goes in `a`, not in the data")
    from core import paths as _rutas
    from core import rust_puente
    from worktree.state import receipt
    candado = os.path.join(_rutas.queue_dir(root), _rutas.QUEUE_LOCK)
    os.makedirs(os.path.dirname(candado), exist_ok=True)
    with open(candado, "a+") as _bloqueo:
        fcntl.flock(_bloqueo, fcntl.LOCK_EX)
        ruta = str(receipt(root, request_id))
        try:
            with open(ruta, encoding="utf-8") as f:
                vigente = json.load(f)
        except OSError:
            vigente = {}
        if not isinstance(vigente, dict):
            vigente = {}
        if vigente.get("status") in _TERMINALES_RECIBO:
            raise ValueError(f"el recibo está en «{vigente.get('status')}»: solo se actualizan recibos abiertos")
        if not vigente.get("status"):
            raise ValueError("falta una entrega con commit")
        vigente = dict(vigente)
        vigente.setdefault("id", request_id)
        vigente.update(cambios)
        nombre = os.path.basename(ruta)
        pid = nombre.split(".json")[0].split(".delivery")[0]
        carga = {k: v for k, v in vigente.items() if not k.startswith("_")}
        carga["id"] = pid
        carga["_sufijo"] = next((s for s in _SUFIJOS_RECIBO if ruta.endswith(s)), "")
        carga["_ruta"] = ruta
        cuerpo = {"id": pid, "datos": carga, "inbox": root,
                  "actor": vigente.get("por") or vigente.get("actor") or "relay-py",
                  "origen": "messaging.store"}
        try:
            return rust_puente.llamar("request transition", cuerpo)
        except RuntimeError as exc:
            raise ValueError(f"projection of {cuerpo['id']} failed: {exc}") from exc


def _registrar_candados_ok(root: str, request_id: str, motivo: str | None, *,
                           sha: str | None = None) -> tuple | None:
    """Deja el motivo de --candados-ok en el recibo antes del merge (CANDADOS-GATE).

    Bridge: los campos los decide el binario (`request.candados_stamp`);
    aquí solo se recogen el recibo y la sesión y se proyecta.
    """
    if not (motivo or "").strip():
        return None
    from worktree.state import receipt
    try:
        datos = json.loads(receipt(root, request_id).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        datos = {}
    firma = _sesion_firma(root)
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.candados_stamp", "motivo": motivo,
        "sha": sha, "pr_head": datos.get("pr_head"),
        "firma": ({"buzon": firma[0], "harness": firma[1], "sesion": firma[2]}
                  if firma is not None else None)})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])
    cambios = respuesta.get("cambios")
    if not isinstance(cambios, dict):
        return None
    _proyectar_cambios(root, request_id, cambios)
    return firma


def _sesion_de_buzon(root: str, buzon: str) -> tuple | None:
    """(harness, sesion) registrados para el buzón, o None (chokepoint PO-TECNICO).

    Lectura pura del registro único, sin concesiones ni efectos: solo dice
    qué sesión ocupa el buzón. Sin registro para el buzón no hay nada que
    fusionar.
    """
    import wakeup.sessions as pm_sessions
    try:
        entrada = pm_sessions.registry(root).get(buzon) or {}
    except Exception:
        return None
    if not isinstance(entrada, dict) or entrada.get("creating"):
        return None
    harness, sesion = entrada.get("harness"), entrada.get("id")
    if not harness or not sesion:
        return None
    return (harness, sesion)


def exigir(project: str, root: str, pr: int, sha: str, ui: bool | None = None) -> list[dict]:
    """El juez solo admite el head registrado que se va a mergear.

    Bridge: la decisión vive en el binario (`request.sign`); la herencia por
    árbol fusionado se recoge de git y no escribe filas nuevas.
    """
    firmas, motivo = _juzgar(project, root, pr, sha, ui)
    if motivo is not None:
        raise ValueError(motivo)
    heredadas = sorted({f["heredada"] for f in firmas if f.get("heredada")})
    if heredadas:
        print("; ".join(heredadas))
    return firmas
