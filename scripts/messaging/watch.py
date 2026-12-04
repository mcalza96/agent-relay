"""ESTRUCTURA-CORTE-INBOX: diagnóstico del PM parado, vigilancia y cupo ocioso."""
from __future__ import annotations

import datetime
import json
import os
import re

import messaging.to_owner as al_dueno
import core.projects as proyectos
import core.roles as roles
import messaging.routing as ruteo
import core.thresholds as umbrales
from core import lecturas, reposo
from core import records as core_records
from core.lecturas import items_nuevos, procesos_en_worktree  # CORTE-CAPAS-MAILBOX
from core.records import FINAL, sesiones  # CORTE-CAPAS-MAILBOX
from worktree import lines as lineas_mod
from worktree.lines import quieto_en_linea
from messaging import identity, launch_queue, opportunities, store
from messaging.identity import estado_puerto, sesiones_puerto, turno_puerto, ms_de
from messaging.launch_queue import devs_procesados, status_recibo, write_request
from messaging.opportunities import corte_arranque, decisiones_pendientes, edad_fila
from messaging.store import BLOQUEO_RE, Message, messages, estado_celda as estado_de_fila


# --- EJEC-DP: diagnostico de PM parado + vigilancia, todo en `check` (sin comando nuevo) ---
#
# Umbrales en UN solo lugar: scripts/umbrales.py (UMBRALES-UNICO, claves dp_*).
# Se leen con umbrales.leer(root) en cada llamada; sin dict propio aqui.
ESTADO_CHECK = ".check-estado.json"  # registro de enviados (sin duplicar nivel)
TICKET_RE = re.compile(r"([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)")


def _dev_buzon_vivo(root: str, buzon: str) -> bool:
    """Pedido vigente con sesión activa para este buzón, según `sesiones`/`estado` del puerto."""
    import board.archive as archivar  # primitiva de archivado existente
    try:
        if os.path.getsize(os.path.join(root, ".wakes.log")) > 256 * 1024:  # como `tick.log`
            archivar.wakes(root, datetime.datetime.now().astimezone(), False)
    except OSError:
        pass
    terminales = FINAL | {"finished", "verified"}  # legados sin recibo real
    procesados = launch_queue.devs_procesados(root)
    sesiones = identity.sesiones_puerto(root)
    for pedido in core_records.launch_records(root):
        sid = pedido.get("session")
        if not sid or sid in procesados or pedido.get("status") in terminales:
            continue
        if identity.estado_puerto(root, sid) != "ocupada":
            continue
        s = next((s for s in sesiones if s.get("id") == sid), {})
        destino = s.get("buzon")
        if destino in (None, "dev") and pedido.get("ticket"):
            destino = f"dev-{pedido['ticket']}"
        if destino != buzon:
            continue
        if pedido.get("id") and launch_queue.status_recibo(root, pedido["id"]) in terminales:
            continue
        return True
    return False


def _lineas_wakes(root: str, corte: datetime.datetime | None = None) -> list[tuple[str, str, bool, list[str]]]:
    """(cruda, pm, woke, ids) de `.wakes.log`; con corte, solo lee el final."""
    try:
        with open(os.path.join(root, ".wakes.log"), "rb") as f:
            if corte is None:
                crudas = f.read().decode("utf-8", "replace").splitlines()
            else:
                pref, tam = corte.strftime("%Y-%m-%d %H:%M"), os.fstat(f.fileno()).st_size
                f.seek(max(0, tam - 65536))
                crudas = f.read().decode("utf-8", "replace").splitlines()
                crudas = crudas[1:] if tam > 65536 else crudas
                crudas = [r for r in crudas if not (r[:4].isdigit() and r[:16] < pref)]
    except OSError:
        return []
    out = []
    for raw in crudas:
        p = raw.split()
        if len(p) >= 4:
            woke = len(p) >= 8 and p[4] == "woke" and p[6] == "for"
            out.append((raw, p[3], woke, p[7:] if woke else []))
    return out


def _sesion_registrada(root: str, pm: str) -> str | None:
    """Id de sesión del buzón en el registro (cualquier harness), o None.

    Sin registro es «sin sesión», no atasco: mide actividad, no vigencia.
    """
    try:
        entrada = sesiones(root).get(pm)
    except Exception:
        return None
    if isinstance(entrada, str):
        return entrada or None
    if isinstance(entrada, dict) and not entrada.get("creating"):
        return entrada.get("id") or None
    return None


def _ultima_actividad(root: str, sid: str | None):
    """Última actividad del puerto en ms desde época, o None sin datos."""
    if not sid:
        return None
    return ms_de(identity.turno_puerto(root, sid).get("cuando"))


def _conteo_wakes(root: str, pm: str, ids: list[str],
                  corte: datetime.datetime | None = None,
                  lineas: list | None = None) -> dict[str, int]:
    """Wakes que nombran ese id para ese buzón sin ack (M-598); `lineas` evita releer.

    BARRIDO-MAQUINA-LENTO: antes se recorría TODO `.wakes.log` por cada id
    (90 buzones × no-leídos × 36 MB). Un solo recorrido cuenta los ids de cada
    línea `woke` y devuelve los pedidos; el resultado es idéntico (un id
    repetido dentro de una línea cuenta una vez, como `mid in wids`).
    """
    lineas = lineas if lineas is not None else _lineas_wakes(root, corte)
    conteos: dict[str, int] = {}
    for _, p, woke, wids in lineas:
        if woke and p == pm:
            for mid in set(wids):
                conteos[mid] = conteos.get(mid, 0) + 1
    return {mid: conteos.get(mid, 0) for mid in ids}


def _tope_reenvios(root: str) -> float:
    """Tope M-598 desde UMBRALES-UNICO (R4 fix 4): reenvios sin ack antes del
    resumen + ATASCO con sesion activa."""
    return umbrales.leer(root)["dp_tope_reenvios"]


def resumen_wake(root: str, pm: str) -> str | None:
    """Resumen del wake al superar el tope de reenvíos (M-598), o la instrucción
    ASISTENTE-DUENO si el buzón del asistente tiene [al-dueño] sin leer. None si
    no hay nada (el wake entrega el cuerpo normal)."""
    noleidos = [m for m in store.messages(root, pm) if m.unread]
    if not noleidos:
        return None
    partes = []
    instr = al_dueno.instruccion(root, pm, noleidos)
    if instr:
        partes.append(instr)
    if any(n > _tope_reenvios(root) for n in
           _conteo_wakes(root, pm, [m.id for m in noleidos]).values()):  # M-598
        ids = ", ".join(m.id for m in noleidos)
        partes.append(f"tienes {len(noleidos)} pendientes: {ids}, haz ack")
    return " ".join(partes) if partes else None


def aviso_wake(root: str, pm: str, sid: str | None):
    """Constructor único del aviso (implementado en `despertar.py`, su núcleo)."""
    import wakeup.wake as despertar  # diferido: despertar importa inbox
    return despertar.aviso_wake(root, pm, sid)


def _despertar_falla(ultimo: str | None) -> bool:
    """La última línea del buzón en `.wakes.log` es un despertar que no entregó."""
    p = (ultimo or "").split()
    return p[4:6] == ["wake", "failed"] or p[4:5] in (["skipped:"], ["busy:"])


def _min_desde(enviado: str, today: datetime.datetime) -> float:
    """Minutos desde el sello `YYYY-MM-DD HH:MM -0300` de un mensaje; 0 si no se lee."""
    try:
        t = datetime.datetime.strptime(enviado.strip(), "%Y-%m-%d %H:%M %z")
    except ValueError:
        return 0.0
    return reposo.minutos_despierto(t, today)


def _diagnostico_buzon(root: str, pm: str, noleidos: list[Message], lineas: list, sid: str | None,
                       today: datetime.datetime, pendientes: list[tuple[str, Message]] | None = None) -> tuple[str, str | None]:
    """(linea, flag de ATASCO o None) del buzon: inactividad + 3 wakes, o
    dp_tope_reenvios wakes (M-598); umbrales de UMBRALES-UNICO. «Bloqueado por»
    = [bloqueo] enviado por el PM y sin responder en cualquier buzón."""
    u = umbrales.leer(root)
    ultimo = next((raw for raw, p, _, _ in reversed(lineas) if p == pm), None)
    conteos = _conteo_wakes(root, pm, [m.id for m in noleidos], lineas=lineas)
    if sid is None:
        sesion_txt, inactiva, mins = "sin sesion registrada", False, None
    else:
        tc = _ultima_actividad(root, sid)
        if tc is None:
            sesion_txt, inactiva, mins = f"sesion {sid}: sin actividad", True, None
        else:
            mins = reposo.minutos_despierto(tc / 1000, today)
            estado = "inactiva" if mins > u["dp_atasco_min"] else "activa"
            sesion_txt = f"sesion {sid}: {estado} hace {mins:.0f} min"
            inactiva = mins > u["dp_atasco_min"]
    if noleidos:
        nl = ", ".join(f"{mid} ({conteos[mid]} wakes)" for mid in conteos)
    else:
        nl = "ninguno"
    if pendientes is None:
        _e = _cargar_estado(root)
        pendientes = opportunities.decisiones_pendientes(root, corte_arranque(_e, today))
        _guardar_estado(root, _e)
    abiertos = sorted(f"{pm2} {m2.id}" for pm2, m2 in pendientes
                      if m2.sender == pm and BLOQUEO_RE.search(m2.text))
    repetidos = [mid for mid, n in conteos.items() if n >= u["dp_atasco_wakes"]]
    topados = [mid for mid, n in conteos.items() if n > u["dp_tope_reenvios"]]
    if abiertos:
        # ESCALA-DUENO R3 (rework claude M-613): el [bloqueo] que el PM ENVIÓ
        # vive en el buzón del PO, no en mensajes propios: PM bloqueado si
        # tiene [bloqueo] enviado y sin responder en CUALQUIER buzón (leído
        # o no; solo la respuesta con cita lo levanta). Uno recibido no exime.
        veredicto, flag = f"bloqueado por {', '.join(abiertos)}", None
    elif topados:
        # M-598: pasado el tope de reenvíos sin ack, ATASCO aunque la sesión
        # esté activa (el wake ya solo entrega resumen).
        detalle = ", ".join(f"{mid} en {conteos[mid]} wakes" for mid in topados)
        veredicto = f"ATASCO (reenvíos sin ack: {detalle}; supera tope {u['dp_tope_reenvios']})"
        flag = f"{pm}: ATASCO reenvíos sin ack ({detalle})"
    elif noleidos and _despertar_falla(ultimo) and _min_desde(noleidos[0].sent, today) > u["dp_atasco_min"]:
        # DESPERTAR-FALLA: 1048 «wake failed» seguidos (23→26-11) con 66 sin leer
        # daban «sin atasco»: un despertar que no entrega no cuenta como wake.
        veredicto = f"ATASCO (el despertar falla: {ultimo})"
        flag = f"{pm}: ATASCO el despertar falla y hay {len(noleidos)} sin leer desde {noleidos[0].sent}"
    elif sid is None:
        veredicto, flag = "sin sesion", None
    elif inactiva and repetidos:
        detalle = ", ".join(f"{mid} en {conteos[mid]} wakes" for mid in repetidos)
        veredicto = f"ATASCO ({sesion_txt}; {detalle})"
        hace = f" hace {mins:.0f} min" if mins is not None else ""
        flag = f"{pm}: ATASCO sesion inactiva{hace} y sin leer repetido ({detalle})"
    else:
        veredicto, flag = "sin atasco", None
    linea = (f"{pm}: ultimo wake: {ultimo or 'sin wakes'}; {sesion_txt}; "
             f"sin leer: {nl}; veredicto: {veredicto}")
    return linea, flag


def _sin_barrido(root: str, gestion: str) -> list[str]:
    import core.projects as proyectos, harness as puerto
    rs = [e["repo"] for e in proyectos.lista() if os.path.realpath(e.get("gestion", "")) == os.path.realpath(gestion)]
    return [f"sin barrido instalado: {r}; corre wake.py --instala-barrido {r}"
            for r in rs if puerto.barrido_instalado(root, r) is False]


def _filas_status(gestion: str, lector=None) -> list[tuple[str, str, list[str]]]:
    """[(epica, ticket, celdas)]; en el fondo vale la celda que él escribió.

    `lector` es el memo del refresco: se lo pasa a la derivación para que el
    predicado de vida no vuelva a abrir las mismas fuentes por cada fila.
    """
    import board.status as status  # noqa: E402  (perezoso: se importan entre sí)
    salida = []
    with status.con_ascendientes():  # un solo `gh pr list` por llamada, no por fila
        for ruta, _, celdas in status.filas(gestion):
            if celdas[0].strip().lower() == "ticket":
                continue
            m = TICKET_RE.match(celdas[0].strip())
            if not m: continue
            e = status.estado_de(celdas[3])
            if not status.en_fondo() and e in status.DERIVADOS:
                celdas = list(celdas); celdas[3] = status.estado_derivado(m.group(1), gestion, celda=celdas[3], lector=lector) + celdas[3][len(e):]
            salida.append((os.path.basename(os.path.dirname(ruta)), m.group(1), celdas))
    return salida


def _empieza(estado: str, *prefs: str) -> bool:
    e = estado.strip().lower()
    return any(e.startswith(p) for p in prefs)


def _cargar_estado(root: str) -> dict:
    try:
        with open(os.path.join(root, ESTADO_CHECK), encoding="utf-8") as f:
            datos = json.load(f)
            return datos if isinstance(datos, dict) else {}
    except (OSError, ValueError):
        return {}


def _guardar_estado(root: str, estado: dict) -> None:
    launch_queue.write_request(os.path.join(root, ESTADO_CHECK), estado)


def _en_cola_de_merge(root: str, ticket: str) -> bool:
    """MERGE-EN-COLA: PR firmada esperando merge, según recibo o cola (una sola fuente)."""
    for fila in core_records.gate_leer(os.path.dirname(os.path.abspath(root))):
        if (fila.get("tipo") == "merge" and fila.get("estado") in core_records.GATE_VIVOS
                and (fila.get("ticket") == ticket
                     or str(fila.get("request_id") or "").startswith(ticket + "--"))):
            return True
    for _pid, datos, _ruta in core_records.recibos(root):
        merge = datos.get("merge_auto")
        if datos.get("ticket") == ticket and isinstance(merge, dict) and merge.get("estado") == "merge-encolado":
            return True
    return False


def _vigilancia(root: str, gestion: str, today: datetime.datetime, estado: dict,
                filas: list[tuple[str, str, list[str]]]) -> tuple[list[str], list[str]]:
    """STOP/reported quietos: [bloqueo] al PO y al asistente, solo ítems nuevos."""
    u, asis, buzon_po = umbrales.leer(root), al_dueno.asistente(root), roles.po(root)
    lineas, flags, ahora = [], [], today.timestamp()
    vistos = estado.setdefault("vigilancia", {})
    avisados = estado.setdefault("avisados", {})
    actuales, candidatas_po, candidatas_asis, datos = set(), [], [], {}
    for epic, ticket, celdas in sorted(filas):
        motivo = estado_de_fila(celdas)
        if not _empieza(motivo, "stop", "reported"):
            continue
        actuales.add(ticket)
        huella = "|".join(celdas)
        reg = vistos.get(ticket)
        if not isinstance(reg, dict) or reg.get("hash") != huella:
            reg = {"epic": epic, "hash": huella, "visto": ahora, "po": False, "tecnica": False}
            vistos[ticket] = reg
        quieto = reposo.minutos_despierto(reg["visto"], ahora)
        detalle = lineas_mod.quieto_en_linea(root, ticket)
        lineas.append(f"vigilancia: {ticket} ({epic}) quieto hace {quieto:.0f} min: {motivo}{detalle}")
        datos[ticket] = (epic, motivo, detalle, quieto)
        en_cola = _en_cola_de_merge(root, ticket)
        if not en_cola and quieto >= u["dp_stop_min"]:
            candidatas_po.append(f"quieto:{ticket}")
        if not en_cola and quieto >= u["dp_po_tecnica_min"]:
            candidatas_asis.append(f"quieto:{ticket}")
    nuevas_po = set(items_nuevos(avisados, f"vigilancia:{buzon_po}", candidatas_po or avisados.get(f"vigilancia:{buzon_po}", [])))
    nuevas_asis = (nuevas_po if asis == buzon_po else
                   set(items_nuevos(avisados, f"vigilancia:{asis}", candidatas_asis or avisados.get(f"vigilancia:{asis}", []))))
    for ticket, (epic, motivo, detalle, quieto) in datos.items():
        clave = f"quieto:{ticket}"
        base = f"[bloqueo] {ticket} ({epic}) quieto hace {quieto:.0f} min"
        texto = f"{base}: {motivo}{detalle} "
        if clave in candidatas_po:
            vistos[ticket]["po"] = True
            if clave in nuevas_po:
                ruteo.enviar(root, "decision", "check", texto + "Revisa su STATUS o reasígnalo.",
                             hecho="vigia:quieto", objeto=ticket, head=str(reg["visto"]))
                flags.append(f"PO: {base}")
        if clave in candidatas_asis:
            vistos[ticket]["tecnica"] = True
            if asis != buzon_po and clave in nuevas_asis:
                aviso = texto.replace(": ", " (ya avisado al PO): ", 1)
                ruteo.enviar(root, "al-dueno", "check", aviso + "Revisa su STATUS o reasígnalo.",
                             hecho="vigia:quieto", objeto=ticket, head=str(reg["visto"]))
                flags.append(f"{asis}: {base}")
    for ticket in [t for t in vistos if t not in actuales]:
        del vistos[ticket]
    return lineas, flags


def _devs_corriendo(root: str, db=None) -> dict:
    """pm -> [tickets] con dev vivo: puerto ocupado o proceso en su worktree.

    LINEA-QUIETA-DEV-VIVO: `inactiva` con el `run` vivo; la vida sale de `wake_nucleo`.
    """
    corriendo: dict = {}
    try:
        registros = core_records.launch_records(root)
    except Exception:
        return corriendo
    for e in registros:
        sid = e.get("session")
        directorio = e.get("directory")
        if sid and (identity.estado_puerto(root, sid) == "ocupada"
                    or (directorio and os.path.isdir(directorio)
                        and lecturas.procesos_en_worktree(directorio))):
            corriendo.setdefault(e.get("pm") or "?", []).append(e.get("ticket") or "?")
    return corriendo


devs_corriendo = _devs_corriendo  # pública: `sweep` la llama sin nombre privado


def _enjambre(root: str, gestion: str, today: datetime.datetime, db=None, estado=None,
              filas: list[tuple[str, str, list[str]]] | None = None) -> tuple[list[str], list[str]]:
    """Sin dev corriendo + sin actividad PM en 10 min + tickets open/pending en
    algun STATUS -> aviso al PO con minutos y lista; sin repetir.
    Umbral desde UMBRALES-UNICO (umbrales.leer)."""
    u = umbrales.leer(root)
    estado = estado if isinstance(estado, dict) else {}
    filas = filas or []
    sids = []
    try:
        registros = sesiones(root)
    except Exception:
        registros = {}
    for pm in registros:
        if roles.es_buzon_gestionado(pm):
            sid = _sesion_registrada(root, pm)
            if sid:
                sids.append(sid)
    ultima = None
    for sid in sids:
        tc = _ultima_actividad(root, sid)
        if tc is not None and (ultima is None or tc > ultima):
            ultima = tc
    abiertos = sorted({t for _, t, c in filas if _empieza(estado_de_fila(c), "open", "pending")})
    corriendo = _devs_corriendo(root)
    if ultima is None:
        return ["enjambre: sin actividad PM registrada, no se evalúa"], []
    quieto = reposo.minutos_despierto(ultima / 1000, today)
    base = (f"enjambre: devs corriendo: {sum(len(v) for v in corriendo.values())}; "
            f"PM quieto hace {quieto:.0f} min; abiertos/pending: "
            f"{', '.join(abiertos) if abiertos else 'ninguno'}")
    enj = estado.setdefault("enjambre", {})
    if not isinstance(enj, dict):
        enj = estado["enjambre"] = {}
    if corriendo or quieto <= u["dp_enjambre_min"] or not abiertos:
        enj.pop("firma", None)
        return [base + "; sin aviso"], []
    firma = "|".join(abiertos)
    if enj.get("firma") == firma:
        return [base + "; ya avisado, no se repite"], []
    ruteo.enviar(root, "decision", "check",
                 f"[bloqueo] enjambre ocioso: sin dev corriendo y sin actividad PM hace {quieto:.0f} min; "
                 f"abiertos/pending: {', '.join(abiertos)}. Revisa las oportunidades o reasigna.")
    enj["firma"] = firma
    return [base + "; avisado al PO"], \
        [f"PO: [bloqueo] enjambre ocioso hace {quieto:.0f} min (abiertos: {', '.join(abiertos)})"]


def _cupo_ocioso(root: str, gestion: str, today: datetime.datetime, estado: dict,
                 lanz: list[dict], filas: list[tuple[str, str, list[str]]]
                 ) -> tuple[list[str], str, str]:
    """Sección de cupo del aviso único (`motivo` None, quietud > umbral): calcula
    la firma estable de tickets; el aviso (`_oportunidades`) lo envía a cada PM
    con `hecho="oportunidad"` y `head="ocioso"`, no en un `[oportunidades]`."""
    u = umbrales.leer(root)
    celdas_por_ticket = {t: c for _, t, c in filas}
    quietos = []
    for item in lanz:
        if item["motivo"] is not None:
            continue
        celdas = celdas_por_ticket.get(item["ticket"])
        mins = edad_fila(celdas, today) if celdas else None
        if mins is not None and mins > u["cupo_ocioso_min"]:
            quietos.append((item, mins))
    vistos = estado.setdefault("cupo_ocioso", {})
    if not isinstance(vistos, dict):
        vistos = estado["cupo_ocioso"] = {}
    if not quietos:
        vistos.pop("firma", None)
        return [f"cupo ocioso: ninguno > {u['cupo_ocioso_min']} min"], "", ""
    firma = "|".join(item["ticket"] for item, _ in quietos)
    detalle = " · ".join(
        f"{item['ticket']} (PM {item['pm']}, {', '.join(item['files'])}) quieto {mins:.0f} min"
        for item, mins in quietos)
    vistos["firma"] = firma
    return ([f"cupo ocioso: {len(quietos)} lanzables quietos > {u['cupo_ocioso_min']} min: "
             + ", ".join(item["ticket"] for item, _ in quietos)], detalle, firma)
