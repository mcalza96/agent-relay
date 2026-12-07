"""Registro único de firmas que autorizan integrar un head exacto.

Bridge (RUST-61): the signing decisions live in the `relay` binary
(`request.sign`, `request.approve`, `request.policy`, `request.ui`,
`request.candados`, `request.double_sign`); this module keeps the same
public API, gathers receipts, rows and mailbox roles, and applies the
effects (writing `aprobaciones.jsonl`, the merge trigger, notices).
Queue, mailbox and git effects stay caller-side.
"""
from __future__ import annotations

from core import main as refmain
from datetime import datetime, timezone
import fnmatch
import json
import os
from pathlib import Path
import re
import sys
import time
import core.roles as roles
import messaging.routing as ruteo
import tomllib

_SHA = re.compile(r"^[0-9a-f]{40}$")
# `preview: si` en la cabecera del ticket (con o sin negrita), única forma de
# pedir UI cuando el proyecto declaró `ui = false`.
_TICKET_PREVIEW = re.compile(
    r"^(?:preview[ \t]*:|\*\*preview:[ \t]*\*\*|\*\*preview\*\*[ \t]*:)[ \t]*si[ \t]*$",
    re.IGNORECASE)
_ROLES = ("po", "tecnica")
MSJ_SIN_ROJO_CON_PEDIDO = ("--sin-rojo solo vale en el retoque del PO (mergear --pr sin pedido registrado); "
                           "en el camino registrado el gate ya corrió en registrar-pr")


def _buzon_de_rol(base: str | os.PathLike | None, rol: str) -> str:
    """Buzón que ocupa hoy `rol` (FIRMA-ROLES-UNIDOS)."""
    return roles.po(base) if rol == "po" else roles.tecnica(base)


def _firmas() -> dict[str, str]:
    """Buzones de los roles al usarlos (ROLES-AL-LLAMAR), sin caché de módulo."""
    return {rol: _buzon_de_rol(None, rol) for rol in _ROLES}


def _roles_de_buzon(base: str | os.PathLike | None, buzon: str) -> frozenset[str]:
    """Roles que ocupa hoy `buzón`: los dos cuando po y técnica coinciden."""
    return frozenset(rol for rol in _ROLES if _buzon_de_rol(base, rol) == buzon)


def politica(project: str, ui: bool = True) -> list[str]:
    """La única regla de firmas: con UI las de `merge_autoriza`, sin UI `tecnica`.

    Bridge: la decisión vive en el binario (`request.policy`); aquí solo se
    recoge la configuración (`roles.config`, reserva `.scrum.toml`).
    """
    clave = "merge_autoriza" if ui else "merge_autoriza_sin_ui"
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.policy", "ui": bool(ui),
        "firmas_config": roles.config(project)["datos"].get(clave)})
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


def _identidad(base: str | os.PathLike | None = None) -> frozenset[str]:
    """Conjunto de roles que ocupa el buzón que firma.

    La identidad es el buzón; los roles salen de él. Un buzón que ocupa po y
    técnica a la vez devuelve los dos, así una sola firma cubre ambos roles.
    """
    buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    ocupados = _roles_de_buzon(base, buzon)
    if not ocupados:
        raise ValueError(f"sin identidad válida en AGENT_RELAY_BUZON "
                         f"({roles.po(base)} o {roles.tecnica(base)})")
    return ocupados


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


def _sign_payload(project: str, root: str, pr: int, sha: str,
                  ui: bool | None) -> dict:
    """Carga útil de `request.sign`: recibos, filas y roles, sin decidir."""
    from worktree.register import head_de_pr
    from worktree.review import devueltas as frenos_del_pm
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
    buzones = {rol: _buzon_de_rol(root, rol) for rol in _ROLES}
    roles_por_buzon = {buzon: sorted(_roles_de_buzon(root, buzon))
                       for buzon in set(buzones.values())}
    sesiones = {}
    for buzon in set(buzones.values()):
        sesion = _sesion_de_buzon(root, buzon)
        sesiones[buzon] = ({"harness": sesion[0], "sesion": sesion[1]}
                           if sesion is not None else None)
    return {
        "op": "request.sign", "pr": pr, "sha": sha, "root": root,
        "registrado": head_de_pr(root, pr), "ui": ui,
        "firmas_config": roles.config(project)["datos"].get(
            "merge_autoriza" if ui else "merge_autoriza_sin_ui"),
        "frenos": frenos_del_pm(root, pr),
        "filas": filas, "misma": misma,
        "buzon_por_rol": buzones, "roles_por_buzon": roles_por_buzon,
        "sesion_por_buzon": sesiones}


def _juzgar(project: str, root: str, pr: int, sha: str,
            ui: bool | None) -> tuple:
    """(firmas, None) o (None, receta): `exigir` sin efectos ni salida."""
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", _sign_payload(project, root, pr, sha, ui))
    if respuesta.get("error"):
        return None, respuesta["error"]
    return respuesta["firmas"], None


def reencolar_espera(gestion: str, *, main_sha: str | None = None) -> list:
    """Vuelven a la cola las esperas cuyo main cambió y ya no falla sus tests.

    La decisión vive junto a la atribución y usa el libro de MAIN-ROJO-UNA-REGLA;
    la cola expone `actualizar` como única API pública de mutación (tope 677).
    Sin gate de main, `fallos_de_main` no conoce el sha nuevo: se reencola igual,
    una sola vez por sha (la fila deja de estar en `espera`).
    """
    import time
    from worktree import evidence as evidencia; from gate import runner as dw_gate; from worktree import state as nucleo
    import gate.queue as gate_cola
    def cambio(pedidos):
        ids = []
        for p in pedidos:
            if p.get("estado") != "espera":
                continue
            project = p.get("project") or ""
            sha = main_sha
            if sha is None:
                try:
                    sha = nucleo.git(project, "rev-parse", dw_gate.MAIN)
                except Exception:
                    continue
            if not sha or sha == p.get("espera_main_sha"):
                continue
            if set(evidencia.fallos_de_main(project)) & set(p.get("espera_tests") or []):
                continue
            ahora = datetime.now().astimezone().isoformat(timespec="seconds")
            p.update(estado="encolado", encolado_ts=time.time(), encolado=ahora,
                     reencolado_de=p.get("id"), reencolado=True,
                     reencolado_main_sha=sha, fin=None)
            p.pop("espera_main_sha", None)
            p.pop("espera_tests", None)
            ids.append(p.get("id"))
        return ids
    return gate_cola.actualizar(gestion, cambio)


def reencolar_rojo_de_base(gestion, pedido_id, main_sha, tests):
    """MERGE-ROJO-DE-BASE: main avanzó desde la base; el pedido vuelve a la cola.

    `reencolado_main_sha` es el candado de un reintento por main nuevo: el
    mismo `(pr, head, main)` nunca se encola dos veces aunque vuelva a caer.
    La decisión vive junto a la atribución; la cola solo expone `actualizar`.
    """
    import time
    import gate.queue as gate_cola
    def cambio(pedidos):
        cambiadas = []
        for p in pedidos:
            if p.get("id") != pedido_id or p.get("reencolado_main_sha") == main_sha:
                continue
            p.update(estado="encolado", encolado_ts=time.time(),
                     encolado=datetime.now().astimezone().isoformat(timespec="seconds"),
                     reencolado_de=p.get("id"), reencolado=True,
                     reencolado_main_sha=main_sha, fin=None)
            p.pop("espera_main_sha", None)
            p.pop("espera_tests", None)
            cambiadas.append(p.get("id"))
        return cambiadas
    return gate_cola.actualizar(gestion, cambio)


def _atribuir_merge(pedido: dict, detalle: str | None) -> tuple:
    """(veredicto, razón, tests, base): atribuye el rojo sobre la base del gate.

    Correr sobre el main de hoy daría `pr-rojo` cuando main se arregló entre
    la fusión y el aviso; la atribución vale solo sobre la base con que corrió.
    """
    from gate import runner as dw_gate
    from worktree.state import git
    tests = dw_gate.tests_del_detalle(detalle)
    project = pedido.get("project")
    if not project:
        return "no-concluyente", "sin proyecto para atribuir", tests, ""
    try:
        base = pedido.get("gate_base") or pedido.get("base") or git(project, "rev-parse", refmain.REF)
        # `pedido["base"]` es la base del pedido original, no la del gate: la
        # fila de gates.jsonl la registró como merge-base(base, F). Atribuir
        # sobre la base cruda da `pr-rojo` falso cuando main ya se arregló.
        fusion = pedido.get("fusion")
        if not pedido.get("gate_base") and fusion:
            base = git(project, "merge-base", base, fusion) or base
        veredicto, razon = dw_gate.atribuir_rojo(project, base, tests)
        return veredicto, razon, tests, base
    except Exception as exc:
        razon = (str(exc).strip().splitlines() or [type(exc).__name__])[0]
        return "no-concluyente", razon, tests, ""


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
    """Sin resultados por infra: aviso único al PO, sin firma ni devolución al PM."""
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
    """Un merge rojo avisa una vez por hecho, con la clave común y bookkeeping propio."""
    import messaging.routing as ruteo
    datos = pedido or {}
    pr = datos.get("pr")
    pm = datos.get("quien") or datos.get("pm")
    head = datos.get("head") or datos.get("sha") or "head sin fijar"
    primera = (str(detalle or "").strip().splitlines() or ["falló sin detalle"])[0]
    clave = ruteo.hecho_merge(pr, head, primera)
    visto = lambda: any(f.get("clase") == clave["hecho"] and f.get("objeto") == clave["objeto"]
                        and f.get("head") == clave["head"] for f in ruteo._leer_hechos(root))
    if visto():
        return None
    nota = ""
    if estado == "rojo":
        veredicto, razon, tests, main = _atribuir_merge(datos, detalle)
        if veredicto == "main-rojo":
            import core.config as _gestion
            gest = (_gestion.raiz_gestion(datos["project"]) if datos.get("project")
                    else str(Path(root).parent))
            import gate.queue as gate_cola
            from worktree import state as nucleo
            actual = main
            if datos.get("project"):
                try:
                    actual = nucleo.git(datos["project"], "rev-parse", refmain.REF) or main
                except Exception:
                    pass
            avanzado = actual != main
            if avanzado:
                reencolar_rojo_de_base(gest, datos.get("id"), actual, tests)
            else:
                gate_cola.poner_en_espera(gest, datos.get("id"), main, tests)
            cola = ("main avanzó y la PR vuelve a la cola" if avanzado
                    else "la PR espera el arreglo y no se devuelve")
            texto = (f"[bloqueo] main rojo: rojo de base, reencolado — "
                     f"{', '.join(tests[:3]) or razon}, main {main[:12]} ya falla esos "
                     f"tests; {cola}, sin pedir nada al PM ni al PO.")
            # Una fila por sha de main: la clave de `estado` la mantiene el libro de estado.
            ruteo.enviar(root, "estado", "mergear", texto, pr=pr,
                         ticket=datos.get("id"), objeto=f"main-rojo:{main}")
            ruteo._escribir_hechos(root, lambda filas: filas + [dict(clave)])
            return texto
        nota = (" · falla solo con tu PR" if veredicto == "pr-rojo"
                else f" · atribución: no concluyente ({razon or 'sin razón declarada'})")
    origen = "merge_auto" if datos.get("merge_auto") else "mergear"
    texto = (f"[bloqueo] merge del PR #{pr} sobre {head}: {primera}. "
             f"Origen {origen}, terminó {estado}; la firma quedó registrada y "
             "el merge no se completó.")
    import gate.queue as gate_cola
    texto += " · " + gate_cola.linea_estado(root, dict(datos, estado=estado)) + nota
    con_autorizacion = bool(re.search(r"candados?|frontera", primera, re.IGNORECASE))
    if con_autorizacion:
        mid = ruteo.enviar(root, "autorizacion", "mergear", texto,
                           pr=pr, ticket=datos.get("id"), **clave)
        texto += (f' Pide autorización con `mergear --pr {pr} --candados-ok "<motivo>"`'
                  f' ({mid or "sin id de autorización"}).')
    ruteo.enviar(root, "tecnico", "mergear", texto, pr=pr, pm=pm,
                 ticket=datos.get("id"), **clave)
    if not con_autorizacion:
        ruteo.enviar(root, "estado", "mergear", texto, pr=pr,
                     ticket=datos.get("id"))
    if not visto():  # `enviar` doblado no escribe: el libro queda por nuestra cuenta
        ruteo._escribir_hechos(root, lambda filas: filas + [
            {"clase": clave["hecho"], "objeto": clave["objeto"], "head": clave["head"]}])
    return texto


def _aviso_falta_preview(root: str, pr: int, pedidos: list) -> str | None:
    """La firma está completa sin UI pero no hay preview registrado: avisa al rol.

    Sin dato de preview se sigue asumiendo UI (fail closed) y no se mergea;
    el aviso trae el comando exacto para registrar `--sin-preview`. Si algún
    recibo ya trae preview real, el `--sin-preview` sería falso y no se avisa.
    """
    from worktree.state import receipt
    linea = None
    for pedido in pedidos:
        try:
            datos = json.loads(receipt(root, pedido).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if datos.get("preview"):
            return None
        if datos.get("linea"):
            linea = datos["linea"]
    if linea is not None:
        comando = (f"python3 scripts/relay.py dev_worktree registrar-preview {root} "
                   f"--linea {linea} --sin-preview")
    else:
        comando = (f"python3 scripts/relay.py dev_worktree registrar-preview {root} "
                   f"--pedido {pedidos[0]} --sin-preview")
    texto = (f"[encargo] la firma de la PR #{pr} está completa sin UI pero no hay "
             f"preview registrado: sin preview se sigue asumiendo UI y no se mergea. "
             f"Si el cambio no tiene UI, el comando es: {comando}")
    clases = (("autorizacion", "estado") if roles.po(root) != roles.tecnica(root)
              else ("autorizacion",))
    for clase in clases:
        ruteo.enviar(root, clase, "aprobar", texto)
    return texto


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


def _mergear_encolado(*args, **kw) -> dict:  # CLI: el rechazo del precheck sale con error
    res = _encolar_cli(*args, **kw)
    if res.get("estado") == "merge-rechazado":
        raise ValueError(res["motivo"])
    return res


def _encolar_cli(root, request_id, pr, candados_ok, *, sin_rojo=None,
                 head=None, merge_auto=False) -> dict:
    """MERGE-EN-COLA punto 3: `mergear` de la CLI encola; el worker completa con turno.

    Vive aquí, no en el shim `dev_worktree.py`, para no exponer superficie nueva
    (candado CORTE-DW: ese módulo solo define `main`).
    """
    from worktree import close as _cierre
    from worktree.state import linea_del_pedido
    if request_id is None:
        if pr is None:
            raise ValueError("indica --pedido o --pr")
        found = _cierre._pedidos_de_pr(root, pr)
        if not found:
            raise ValueError(f"PR #{pr} sin pedido: no hay retoque propio; crea el pedido con un PM")
        lineas = {linea_del_pedido(root, i) for i in found}
        if len(lineas) == 1 and None not in lineas:
            return encolar_merge(
                _cierre._entry(root, found[0]), root=root,
                candados_ok=candados_ok, head=head, pr=pr, linea=lineas.pop(),
                merge_auto=merge_auto)
        request_id = _cierre._pedido_de_pr(root, pr)
    # Tras resolver el pedido: sin pedido manda a crearlo; con pedido, --sin-rojo
    # se rechaza igual que en `cierre.mergear` (un solo mensaje, M-742).
    if (sin_rojo or "").strip():
        raise ValueError(MSJ_SIN_ROJO_CON_PEDIDO)
    return encolar_merge(
        _cierre._entry(root, request_id), root=root,
        candados_ok=candados_ok, head=head, pr=pr, request_id=request_id,
        merge_auto=merge_auto)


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
    import messaging.mailbox as inbox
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
    lanzamientos = {e.get("id"): e for e in inbox.launch_records(root) if e.get("project")}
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


def _registrar_sin_preview(root: str, pr: int) -> None:
    """Registra el preview vacío de los pedidos del PR por el camino de registrar-preview.

    Corre antes de mirar la política: la firma que completa la política ya ve
    el preview registrado y no dispara el aviso de olvido. Un recibo con
    preview real se rechaza; nunca se pisa.
    """
    from worktree.state import receipt
    from worktree.preview import register_preview
    from worktree.register import _pedidos_de_pr
    pedidos = _pedidos_de_pr(root, pr)
    if not pedidos:
        raise ValueError(f"PR #{pr}: no hay pedidos para registrar --sin-preview")
    for pedido in pedidos:
        if json.loads(receipt(root, pedido).read_text(encoding="utf-8")).get("preview"):
            raise ValueError(f"el pedido {pedido} ya tiene preview real; no se pisa con --sin-preview")
    for pedido in pedidos:
        register_preview(root, pedido, pr, None, None, None, None)


def aprobar(root: str, pr: int, sha: str, nota: str | None = None,
            candados_ok: str | None = None, sin_preview: bool = False) -> dict:
    """Bridge: la validación vive en el binario (`request.approve`); aquí
    solo se recoge la identidad y se aplican los efectos (fila, merge, aviso).
    """
    if not isinstance(pr, int) or pr < 1:
        raise ValueError("--pr debe ser entero positivo")
    if not _SHA.fullmatch(sha):
        raise ValueError("--sha debe ser un SHA completo de 40 caracteres hexadecimales")
    if sin_preview:
        _registrar_sin_preview(root, pr)
    ocupados = _identidad(root)
    import harness as puerto
    buzon = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    firma = puerto.sesion_registrada(root, buzon)
    import messaging.mailbox as inbox
    from core.config import raiz_gestion
    proyectos = {e["project"] for e in inbox.launch_records(root) if e.get("project")}
    if len(proyectos) != 1:
        raise ValueError(f"aprobar: el buzón no apunta a un único proyecto ({len(proyectos)})")
    project = proyectos.pop()
    ui = _ui_de_pr(root, pr) is not False
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.approve", "pr": pr, "sha": sha, "ui": ui,
        "firmas_config": roles.config(project)["datos"].get(
            "merge_autoriza" if ui else "merge_autoriza_sin_ui"),
        "ocupados": sorted(ocupados), "filas": _filas_de_pr(project, pr),
        "firma": ({"harness": firma[0], "sesion": firma[1]}
                  if firma is not None else None)})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])
    por = respuesta["por"]
    if (candados_ok or "").strip():
        from worktree.register import _pedidos_de_pr
        for pedido in _pedidos_de_pr(root, pr):
            _registrar_candados_ok(root, pedido, candados_ok, sha=sha)
    path = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    path.parent.mkdir(parents=True, exist_ok=True)
    fila = {"pr": pr, "sha": sha, "por": por,
            "fecha": datetime.now(timezone.utc).isoformat(timespec="seconds")}
    if firma is not None:
        fila["harness"] = firma[0]
        fila["sesion"] = firma[1]
    if nota:
        fila["nota"] = nota
    with path.open("a", encoding="utf-8") as archivo:
        archivo.write(json.dumps(fila, ensure_ascii=False) + "\n")
    # Una firma mergea si la PR ya cumple la política, aunque la complete
    # una herencia por árbol fusionado anterior a esta firma. La guarda de entrega
    # `delivered` impide re-mergear una PR cerrada. El bloque vive en
    # `merge_si_cumple`, que también llama `registrar-pr` al completar.
    merge_auto = merge_si_cumple(root, pr, sha)
    if merge_auto is not None:
        fila["merge_auto"] = merge_auto
    if (merge_auto or {}).get("estado") == "merge-pendiente" and ui and not sin_preview \
            and _cumple(project, root, pr, sha, False):
        # Firma completa sin UI pero con UI asumida (fail closed) no alcanza:
        # no se mergea y antes se salía en silencio. Avisa a los buzones
        # del rol con el comando exacto; la política no cambia.
        from worktree.register import _pedidos_de_pr
        pedidos = _pedidos_de_pr(root, pr)
        if pedidos:
            aviso = _aviso_falta_preview(root, pr, pedidos)
            if aviso is not None:
                fila["aviso_preview"] = aviso
    return fila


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
    from messaging.store import proyectar_recibo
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


def _rechazar_doble_firma(root: str, project: str, pr: int, sha: str,
                          por: str, firma: tuple) -> None:
    """PO-TECNICO: nunca dos firmas del mismo actor en el mismo PR y SHA.

    Bridge: la decisión vive en el binario (`request.double_sign`); aquí
    solo se recogen las filas del registro único.
    """
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {
        "op": "request.double_sign", "pr": pr, "sha": sha, "por": por,
        "filas": _filas_de_pr(project, pr),
        "firma": ({"harness": firma[0], "sesion": firma[1]}
                  if firma is not None else None)})
    if respuesta.get("error"):
        raise ValueError(respuesta["error"])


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
