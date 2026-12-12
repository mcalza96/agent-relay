"""Registro único de firmas que autorizan integrar un head exacto.

Bridge (RUST-61, config en Rust en RUST-93B1): las decisiones y la config
viven en el binario; aquí se reúnen recibos, filas y sesiones y se aplican
los efectos. Queue, mailbox y git siguen del lado del llamador.
"""
from __future__ import annotations

from core import main as refmain
from datetime import datetime
import fnmatch
import json
import os
from pathlib import Path
import re
import sys
import time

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
    from core import rust_puente
    filas = _filas_de_pr(project, pr)
    misma = {}
    for fila in filas:
        origen = fila.get("sha")
        if (origen != sha and isinstance(origen, str) and _SHA.fullmatch(origen)):
            try:
                misma.setdefault(origen, bool(rust_puente.llamar(
                    "gate_cola", {"op": "fusion.same", "project": project,
                                  "a": origen, "b": sha})["misma"]))
            except Exception:
                misma.setdefault(origen, False)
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


def _despertar_cola(gestion: str) -> None:
    """GATE-PASO: one native step (`relay gate_cola paso`), detached; no drainer waits."""
    import subprocess
    from core import rust_puente
    binario = rust_puente._binario()
    if binario is None:
        return
    ses = os.path.join(gestion, ".sesiones")
    os.makedirs(ses, exist_ok=True)
    with open(os.path.join(ses, "gate-paso.log"), "a", encoding="utf-8") as log:
        subprocess.Popen([str(binario), "gate_cola", "paso", gestion], cwd=ses,
                         stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                         start_new_session=True)


def reintentar(gestion: str, pedido: dict) -> dict | None:
    """Un `interrumpido` vuelve a la fila una vez por (pr, head, main); agotado, None."""
    from core import rust_puente
    if not pedido or pedido.get("estado") != "interrumpido": return None
    if pedido.get("reencolado"): return None  # ya es el reintento: sin bucle
    salida = rust_puente.llamar("gate_cola", {
        "op": "cola.reintentar", "gestion": gestion, "pedido": pedido,
        "ahora_ts": time.time(),
        "ahora_iso": datetime.now().astimezone().isoformat(timespec="seconds")})
    fila = salida.get("fila")
    if fila is not None:
        _despertar_cola(gestion)
    return fila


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


def _encolar(project: str, *, sha: str, tipo: str, ticket: str | None = None,
               pr: int | None = None, clase: str = "mejora",
               quien: str | None = None, etapa: str | None = None,
               gate_base: str | None = None, **carga) -> dict:
    """Enqueue and return; the decision (dedup, replacement, seq) lives in the binary."""
    import contextlib
    import signal
    import core.config as _g
    from core import rust_puente
    if carga.get("root"):
        abs_root = _g.buzon(carga["root"])
        carga["root"] = carga["root"] if os.path.isabs(carga["root"]) else abs_root
    if tipo not in ("merge", "entrega"):
        raise ValueError(f"tipo de gate desconocido: {tipo!r}")
    gest = _g.raiz_gestion(project)
    nombre = os.path.basename(os.path.abspath(project))
    ahora_ts, ahora_iso = time.time(), datetime.now().astimezone().isoformat(timespec="seconds")
    nuevo = {"proyecto": project, "nombre": nombre, "sha": sha, "tipo": tipo,
             "head": carga.get("head"), "pr": pr, "ticket": ticket,
             "clase": clase, "quien": quien, "etapa": etapa,
             "ahora_ts": ahora_ts, "ahora_iso": ahora_iso,
             "extra": {"encolado": ahora_iso, "gate_base": gate_base, **carga}}
    salida = rust_puente.llamar("gate_cola", {"op": "cola.enqueue", "gestion": gest,
                                              "nuevo": nuevo, "ahora_iso": ahora_iso})
    if "error" in salida:
        raise ValueError(salida.get("mensaje") or salida)
    if salida.get("dueno_reemplazado"):
        for fn in (os.killpg, os.kill):
            with contextlib.suppress(OSError):
                fn(salida["dueno_reemplazado"], signal.SIGKILL)
    pedido = salida["fila"]
    _despertar_cola(gest)
    from worktree import state as nucleo
    if (tipo == "entrega" and carga.get("root") and carga.get("request_id")
            and nucleo.receipt(carga["root"], carga["request_id"]).exists()):
        # RUST-25 + RUST-93B2-HUBS-OPS B2: the guarded door re-verifies
        # `_commit` for `sin_entrega → en_gate` (native, no hub import).
        from core.receipt_contract import transicionar as _transicionar
        _transicionar({"id": carga["request_id"], "inbox": carga["root"],
                       "a": "en_gate", "commit": sha, "datos": {}})
    return pedido


def encolar_merge(entry: dict, *, root: str, candados_ok: str | None,
                  head: str, pr: int, linea: str | None = None,
                  request_id: str | None = None, merge_auto: bool = True,
                  sin_rojo: str | None = None) -> dict:
    """MERGE-EN-COLA: encola el merge y vuelve al tiro (`merge-encolado`).

    Origen línea o request_id,
    `head=sha`, `candados_ok` y `merge_auto=True`. El worker lo completa con
    `continuar_merge`, con turno; quien encola no corre ninguna suite.
    """
    from worktree.state import clase_del_pedido
    candados_ok = candados_ok_vigente(root, pr, candados_ok, head)
    from worktree.merge_precheck import rechazo  # PRECHECK: antes de la fila, no en el worker
    if r := rechazo(entry, root, pr, head, candados_ok, merge_auto, linea=linea):
        return r
    pedido = _encolar(
        entry["project"], sha=head, tipo="merge",
        ticket=entry.get("ticket"), pr=pr,
        clase=clase_del_pedido(entry), quien=entry.get("pm"),
        etapa="merge", root=root, db_path="",
        candados_ok=candados_ok, merge_auto=merge_auto, sin_rojo=sin_rojo,
        head=head,
        origen={"linea": linea, "pr": pr} if linea is not None
        else {"request_id": request_id, "pr": pr})
    return {"estado": "merge-encolado", "gate_pedido": pedido["id"]}


def merge_si_cumple(root: str, pr: int, sha: str | None = None, *,
                    avisar: bool = True) -> dict | None:
    """Único punto del merge automático: política cumplida sobre el head de la PR.
    Devuelve un dict si hay head registrado y pedidos de un solo proyecto:
    `merge-encolado` o `merge-pendiente` con el `aviso` de `exigir`; si no, None.

    Lo llaman `revisar ok` y `registrar-pr`/`completar` sin sha (MERGE-HEAD-DE-LA-PR),
    y `aprobar` con la firma que completa la política. Los tres mergean sobre el
    mismo sha: el `pr_head` registrado, resuelto por `registro.head_de_pr`. Si
    `aprobar` pasa otro sha, se descarta. Así firma→registro y registro→firma
    terminan igual (MERGE-AL-REGISTRAR). Sin pedidos, sin head o sin política
    cumplida no hace nada.

    MERGE-EN-COLA (opción 1 del dueño): encola el pedido `tipo="merge"` y vuelve
    al tiro con `merge-encolado`. El worker lo corre con turno y desde ahí sale
    el aviso del resultado (mergeado o bloqueo), sin borrar firmas. `avisar` se
    conserva por compatibilidad con `registrar-pr`: ya no hay aviso en línea,
    así que tampoco hay segundo mensaje al PO.
    """
    from core.records import launch_records as _lanzamientos
    from worktree.state import receipt
    from worktree.register import _pedidos_de_pr, head_de_pr
    try:
        head = head_de_pr(root, pr)
    except ValueError:
        return None
    if head is None:
        return None
    if sha is not None and sha != head:
        print(f"merge_si_cumple: PR #{pr}: el sha {sha[:12]} no es el head "
              f"registrado {head[:12]}; no se encola", file=sys.stderr)
        return None
    pedidos = _pedidos_de_pr(root, pr)
    if not pedidos:
        return None
    # Mismo origen que `aprobar`: el lanzamiento único del buzón. El recibo
    # puede no existir en pruebas con dobles; el proyecto sí está en el log.
    lanzamientos = {e.get("id"): e for e in _lanzamientos(root) if e.get("project")}
    proyectos = {e["project"] for e in lanzamientos.values()}
    if len(proyectos) != 1:
        return None
    project = proyectos.pop()
    ui = _ui_de_pr(root, pr) is not False
    if not _cumple(project, root, pr, head, ui):
        return {"estado": "merge-pendiente",
                "aviso": _motivo_pendiente(project, root, pr, head, ui) or "política sin cumplir"}
    datos = {}
    try:
        datos = json.loads(receipt(root, pedidos[0]).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        pass
    lanzamiento = lanzamientos.get(pedidos[0], {})
    entry = {**lanzamiento, "project": project,
             "gestion": lanzamiento.get("gestion") or str(Path(root).parent),
             "ticket": lanzamiento.get("ticket") or datos.get("ticket"),
             "pm": lanzamiento.get("pm")}
    from worktree.state import linea_del_pedido
    lineas = {linea_del_pedido(root, i) for i in pedidos}
    linea = lineas.pop() if len(lineas) == 1 else None
    return encolar_merge(entry, root=root,
                         candados_ok=None, head=head, pr=pr,
                         linea=linea, request_id=None if linea else pedidos[0])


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
    from core.receipt_contract import proyectar_recibo
    proyectar_recibo(root, request_id, **cambios)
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
