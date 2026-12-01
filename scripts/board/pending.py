#!/usr/bin/env python3
"""Proyección de solo lectura de lo pendiente (PENDIENTES-PROYECCION, D2).

`pendientes(root, buzon)` muestra lo que el código ya deriva, para el PO o para
un PM, sin escribir nada: no envía mensajes, no guarda `.check-estado.json` y no
marca la cola de gates. Además tiene el cálculo puro de oportunidades, que
comparte con el aviso de `inbox._oportunidades`: una sola fuente para la foto y
para el evento, sin duplicar motivos ni textos.
"""
from __future__ import annotations

import argparse
import datetime
import glob
import os
import queue
import re
import sys
import threading

import messaging.to_owner as al_dueno
import board.focus as focus
from core import reposo
from core.records import GATE_VIVOS, gate_leer, gate_orden  # CORTE-CAPAS-BOARD: capa 0
import messaging.mailbox as inbox
import board.launchable as lanzables
import core.roles as roles
import core.thresholds as umbrales
from worktree.merged_pr import _aviso_pr  # CORTE-CAPAS-MAILBOX: fuente directa
from messaging import resuelto  # AVISO-OBSOLETO-SE-CIERRA: módulo nuevo del paquete
from messaging.mailbox import (_decisiones_pendientes, _deps_fila, _empieza,
                   _entregas_abiertas, _estado,
                   _lanzables_y_oportunidades_datos, _orden_drop, OPO_TERMINAL)

try:
    import board.status as status
except ImportError:  # pragma: no cover - los scripts siempre están juntos
    status = None


def _corte(estado: dict, today: datetime.datetime) -> datetime.datetime:
    """Corte ya guardado, o hoy: sin fijarlo en el estado (eso lo hace el aviso)."""
    raw = estado.get("corte_arranque") if isinstance(estado, dict) else None
    if isinstance(raw, str):
        try:
            return datetime.datetime.strptime(raw, inbox.FMT)
        except ValueError:
            pass
    return today


def firmas_pendientes(root: str, today: datetime.datetime, umbral: float | None = None,
                      abiertas: list | None = None) -> list[dict]:
    """PRs registradas quietas más del umbral: única fuente para el aviso y `estado`.

    Cada fila trae `pid`, `path`, `datos`, `ticket`, `minutos`, `texto`,
    `etiqueta` y `mergeada`. No envía ni escribe: solo lee recibos y consulta el
    estado de cada PR una vez por pasada (mismo caché que `_aviso_pr`).
    """
    umbral = umbrales.leer(root)["po_espera_min"] if umbral is None else umbral
    abiertas = _entregas_abiertas(root) if abiertas is None else abiertas
    ahora = today.timestamp()
    mergeadas: dict = {}  # una sola consulta gh por PR durante la pasada
    from worktree.merged_pr import _propuesta_mergeada  # import diferido: comparte caché
    filas: list[dict] = []
    for pid, path, datos, _pm, ticket in abiertas:
        if "pr" not in datos:
            continue
        try:
            quieto = reposo.minutos_despierto(os.path.getmtime(path), ahora)
        except OSError:
            continue
        if quieto <= umbral:
            continue
        ya_mergeada = _propuesta_mergeada(root, pid, datos, ticket, mergeadas) is not None
        texto, etiqueta = _aviso_pr(root, pid, datos, ticket, quieto, mergeadas)
        filas.append({"pid": pid, "path": path, "datos": datos, "ticket": ticket,
                      "minutos": quieto, "texto": texto, "etiqueta": etiqueta,
                      "mergeada": ya_mergeada, "pm": _pm})
    return filas


def oportunidades_items(root: str, gestion: str, today: datetime.datetime,
                        filas: list, previo: dict | None = None,
                        lanz: list[dict] | None = None,
                        corte: datetime.datetime | None = None,
                        db=None, estado: dict | None = None, ya_enviado=None
                        ) -> tuple[list[tuple[str, str]], list[tuple], list[str], list[dict]]:
    """Cálculo de los ítems de oportunidades: no envía ni guarda nada.

    Lo usan `_oportunidades` (aviso) y la proyección. El corte y el estado se
    leen; solo el aviso decide qué es nuevo. Retorna (items, quietas, flags_q,
    rutas): `items` sigue siendo (línea, etiqueta) y `rutas` trae el dueño y la
    clave (hecho, objeto, head) de cada uno. `ya_enviado` lo inyecta el aviso
    (que ya importa `ruteo`) para filtrar la PR sin merge cuya firma salió; aquí
    no se importa `ruteo` para no crear la arista board -> messaging.
    """
    umbral_espera = umbrales.leer(root)["po_espera_min"]
    ahora = today.timestamp()  # la vigilancia también mide quietud sobre `today`
    por_ticket, cerrados = _lanzables_y_oportunidades_datos(filas, root)
    abiertas = _entregas_abiertas(root)
    from worktree.pr_watch import oportunidades_lineas_quietas  # import diferido: pr_watch importa inbox
    estado = estado if isinstance(estado, dict) else {}
    previo = previo if isinstance(previo, dict) else {}
    corte = corte or _corte(estado, today)
    quietas, flags_q = oportunidades_lineas_quietas(
        root, today, db, _decisiones_pendientes(root, corte))
    if lanz is None:
        lanz = lanzables.lanzables(gestion)
    items: list[tuple[str, str]] = []
    rutas: list[dict] = []

    for item in lanz:
        t, pm, motivo = item["ticket"], item["pm"], item["motivo"]
        if motivo not in (None, "sin archivos declarados"):
            continue  # los bloqueos los reporta el aviso de cupo, con su motivo
        epic = por_ticket[t][0][0]
        if motivo is None:
            destino = f" --linea {item['linea']}" if item.get("linea") else ""
            items.append((f"lanzable: {t} ({epic}, {', '.join(item['files'])}). "
                          f"Comando: python3 scripts/relay.py inbox lanzar {root} --pm {pm} --ticket {t}"
                          f"{destino} --prompt <ruta-al-prompt> --repo <repo>", t))
            rutas.append({"clave": t, "pm": pm, "objeto": t,
                          "head": "lanzable", "categoria": "lanzable"})
        else:
            items.append((f"sin archivos declarados: {t} ({epic}) no trae `## Files`, no es lanzable. "
                          f"Accion: declara sus archivos en epic-*/tickets/{t}.md o muevelo a dropped: "
                          f"{_orden_drop(gestion, t)}", t))
            rutas.append({"clave": t, "pm": "", "objeto": t,
                          "head": "", "categoria": "po"})

    for firma in firmas_pendientes(root, today, umbral=umbral_espera, abiertas=abiertas):
        texto, etiqueta = firma["texto"], firma["etiqueta"]
        datos = firma["datos"]
        pr = datos.get("pr")
        objeto = (f"{datos.get('pr_repo') or 'repo'}#{pr}" if pr is not None
                  else etiqueta)
        head = datos.get("pr_head") or ""
        if texto.startswith("espera:") and "sin merge" in texto:
            if ya_enviado is not None and ya_enviado("firma", objeto, head):
                continue  # la firma de este head ya salió: no se emite
            categoria = "sin-merge"
        elif texto.startswith("devuelta, esperando"):
            categoria = "devuelta"
        else:
            categoria = "po"  # PR mergeada → proponer cierre
        items.append((texto, etiqueta))
        rutas.append({"clave": etiqueta, "pm": firma.get("pm") or "",
                      "objeto": objeto, "head": head, "categoria": categoria})

    vistos = estado.get("vigilancia")
    if isinstance(vistos, dict):
        actuales = {ticket: (epic, "|".join(celdas)) for epic, ticket, celdas in filas}
        for ticket, reg in sorted(vistos.items()):
            if not isinstance(reg, dict) or not previo.get(ticket, (False, False)) == (True, True):
                continue
            actual = actuales.get(ticket)
            if actual is None or actual[1] != reg.get("hash"):
                continue
            quieto = reposo.minutos_despierto(reg["visto"], ahora)
            asis = al_dueno.asistente(root)  # identidad del rol, nunca un nombre a mano
            items.append((f"plazo vencido: {ticket} ({actual[0]}) quieto hace {quieto:.0f} min pese a los "
                          f"avisos a PO y {asis}. Accion: interven a mano (reasigna o cierra el ticket)",
                          ticket))
            rutas.append({"clave": ticket, "pm": "", "objeto": ticket,
                          "head": "", "categoria": "po"})

    for item in lanz:
        t = item["ticket"]
        epic, celdas = por_ticket[t][0]
        for d in _deps_fila(celdas, t):
            if d not in por_ticket or d in cerrados:
                continue
            estados = sorted({_estado(c).strip() for _, c in por_ticket[d]})
            if not all(_empieza(e, *OPO_TERMINAL) for e in estados):
                continue
            items.append((f"traba: {t} ({epic}) espera a {d} ({', '.join(estados)}), que no se va a entregar. "
                          f"Accion: python3 scripts/relay.py status depende {gestion} {t} {','.join(x for x in _deps_fila(celdas, t) if x != d) or '—'}, o mueve {t} a dropped: {_orden_drop(gestion, t)}", f"{t}<-{d}"))
            rutas.append({"clave": f"{t}<-{d}", "pm": "", "objeto": t,
                          "head": "", "categoria": "po"})

    return items, quietas, flags_q, rutas


def oportunidades_lineas(items: list[tuple[str, str]], quietas: list[tuple]) -> list[str]:
    """Texto de los ítems de oportunidades, igual para aviso y proyección."""
    if not items and not quietas:
        return ["oportunidades: ninguna"]
    return ([f"oportunidad: {texto}" for texto, _ in items]
            + [f"oportunidad: {t}" for t, _, _ in quietas])


def _sin_recibo_en_main(gestion: str | None, filas: list) -> list[str]:
    """Tickets en main sin recibo (D7, solo detección).

    INTEGRADO-SIN-RECIBO (ticket 4) aún no publica el detector en `status`;
    este es el único punto a conectar cuando llegue. Mientras tanto la
    proyección no inventa este pendiente.
    """
    detector = getattr(status, "sin_recibo_en_main", None) if status else None
    if detector is None or not gestion:
        return []
    return [f"en main sin recibo: {t}" for t in detector(gestion)]


def _cola_gates(gestion: str | None, today: datetime.datetime) -> list[str]:
    """La cola de gates sin el aviso de tope de `seccion_check` (esa sí escribe).

    Mismo formato de líneas: la proyección solo lee `gate-cola.jsonl`.
    """
    if not gestion:
        return ["cola-gates: sin gestión"]
    try:
        pedidos = gate_leer(gestion)
    except Exception as exc:
        return [f"cola-gates: sin lectura ({exc})"]
    vivos = sorted((p for p in pedidos if p.get("estado") in GATE_VIVOS),
                   key=gate_orden)
    if not vivos:
        return ["cola-gates: vacia"]
    espera_n = sum(1 for p in vivos if p.get("estado") == "encolado")
    ahora = today.timestamp()
    lineas = [f"cola-gates: {espera_n} en espera, {len(vivos) - espera_n} corriendo"]
    for lugar, p in enumerate(vivos, 1):
        quien = p.get("quien") or "sin-dueno"
        que = p.get("tipo") or "?"
        if p.get("pr") is not None:
            que += f" PR#{p['pr']}"
        if p.get("ticket"):
            que += f" {p['ticket']}"
        clase = f" {p['clase']}" if p.get("clase") else ""
        espera = max(0.0, ahora - p.get("encolado_ts", ahora))
        lineas.append(f"  {p.get('id')} {que}{clase} {quien}: lugar {lugar} de {len(vivos)}, "
                      f"{p.get('estado')} {espera:.0f} s (desde {p.get('encolado') or '?'})")
    return lineas


def _planes(gestion: str | None, filas: list, lanz: list[dict]) -> list[str]:
    """Avance de los planes declarados en decisiones/ (`tickets: A, B, C`).

    Solo lectura: ni el lint ni la proyección escriben el tablero. El motivo del
    ticket que sigue es el de `lanzables` (una sola fuente de motivos); si no
    tiene fila, se usa la celda del estado.
    """
    if not gestion:
        return []
    dec = os.path.join(gestion, "decisiones")
    if not os.path.isdir(dec):
        return []
    estados = {t: inbox._estado(celdas) for _, t, celdas in filas}
    motivos = {f["ticket"]: f.get("motivo") for f in lanz if f.get("motivo")}
    lineas = []
    for ruta in sorted(glob.glob(os.path.join(dec, "*.md"))):
        with open(ruta, encoding="utf-8") as f:
            tickets = focus.tickets_header(f.read())
        if not tickets:
            continue
        av = focus.avance_plan(tickets, estados, motivos)
        nombre = os.path.basename(ruta)
        if av["sigue"] is None:
            lineas.append(f"plan {nombre}: {av['main']}/{av['total']} en main; archívalo")
        else:
            lineas.append(f"plan {nombre}: {av['main']}/{av['total']} en main; "
                          f"sigue {av['sigue']} ({av['motivo']})")
    return lineas


def _po(root: str, gestion: str | None, today: datetime.datetime, estado: dict) -> list[str]:
    """Oportunidades, decisiones sin respuesta, cola de gates, planes y sin recibo."""
    filas = inbox._filas_status(gestion) if gestion else []
    lanz = lanzables.lanzables(gestion) if gestion else []
    corte = _corte(estado, today)
    cupo_lineas, cupo_detalle, _ = (inbox._cupo_ocioso(root, gestion, today, estado, lanz, filas)
                                    if gestion else ([], "", ""))
    items, quietas, _flags, _rutas = oportunidades_items(
        root, gestion, today, filas, previo=inbox._previo_vigilancia(estado), lanz=lanz,
        corte=corte, db=None, estado=estado)
    lineas = ["PO:"] + oportunidades_lineas(items, quietas) + cupo_lineas
    if cupo_detalle:  # mismo detalle que viaja en el [oportunidades]
        lineas.append(f"cupo ocioso: {cupo_detalle}")
    # AVISO-OBSOLETO-SE-CIERRA (R2): lo ya resuelto no se proyecta como
    # pendiente, pero la proyección ni escribe ni consulta la red: `red=False`
    # resuelve las PRs con los recibos locales.
    pendientes, _ = resuelto.revisar(root, _decisiones_pendientes(root, corte),
                                      marcar=False, red=False)
    for pm, mensaje in pendientes:
        lineas.append(f"decision sin respuesta: {pm} {mensaje.id}: {mensaje.text}")
    lineas.extend(_cola_gates(gestion, today))
    lineas.extend(_planes(gestion, filas, lanz))
    lineas.extend(_sin_recibo_en_main(gestion, filas))
    return lineas


def _pm(root: str, gestion: str | None, buzon: str, today: datetime.datetime,
        estado: dict) -> list[str]:
    """Filas no cerradas con su motivo, entregas abiertas y no leídos del PM."""
    lineas = [f"{buzon}:"]
    lanz = (lanzables.lanzables(gestion) if gestion else [])
    mias = [f for f in lanz if f.get("pm") == buzon]
    if not mias:
        lineas.append("filas: ninguna sin cerrar")
    for fila in mias:
        archivos = ", ".join(fila.get("files") or [])
        lineas.append(f"fila: {fila['ticket']} ({archivos}): "
                      f"{fila.get('motivo') or 'lanzable'}")
    abiertas = [e for e in _entregas_abiertas(root) if e[3] == buzon]
    if not abiertas:
        lineas.append("entregas: ninguna abierta")
    for pid, _path, datos, _pm, ticket in abiertas:
        lineas.append(f"entrega: {pid} (status {datos.get('status') or '?'}, "
                      f"ticket {ticket or '?'}) {datos.get('linea') or ''}".rstrip())
    # R2: los encargos no se filtran nunca. Un sha en main en un [encargo]
    # no significa que el encargo esté resuelto: sigue en el hook del PM.
    noleidos = [m for m in inbox.messages(root, buzon) if m.unread]
    if not noleidos:
        lineas.append("no leidos: ninguno")
    for mensaje in noleidos:
        lineas.append(f"no leido: {mensaje.id} from {mensaje.sender} · {mensaje.text}")
    return lineas


def pendientes(root: str, buzon: str | None = None,
               today: datetime.datetime | None = None) -> str:
    """Lo pendiente de `buzon` sobre la gestión de `root`, sin escribir nada."""
    root = os.path.abspath(root)
    today = today or datetime.datetime.now().astimezone()
    buzon = buzon or inbox.buzon_propio(root) or roles.po(root)
    estado = inbox._cargar_estado(root)
    gestion = inbox._gestion_de(root)
    if buzon == roles.po(root):
        lineas = _po(root, gestion, today, estado)
    else:
        lineas = _pm(root, gestion, buzon, today, estado)
    return "\n".join(lineas) + "\n"


# ANCLA-CON-PENDIENTES (D3/D4): el bloque que `relay ancla` agrega al ancla.
# El tope de tamano lo fija D3 (2 KB); el de tiempo lo fija el dueno en
# `umbrales.pendientes_tope_s` y mientras no lo fije no hay deadline activo.
TOPE_BLOQUE_BYTES = 2 * 1024
ETIQUETA = "[pendientes]"
NO_CALCULADO = "[pendientes] no calculado"
COLA = "… y {n} más: `relay pendientes`"
_POR_UMBRALES = object()  # distingue "usa el umbral" de "sin tope"


def _recorta(texto: str, tope: int = TOPE_BLOQUE_BYTES) -> str:
    """Cabeza del texto recortada por BYTES; la cola dice cuántas líneas faltan."""
    lineas = texto.splitlines()
    visibles: list[str] = []
    for linea in lineas:
        propuesta = visibles + [linea]
        if len("\n".join(propuesta).encode("utf-8")) > tope:
            break
        visibles = propuesta
    if len(visibles) == len(lineas):
        return "\n".join(visibles)
    while True:
        faltan = len(lineas) - len(visibles)
        cola = COLA.format(n=faltan)
        propuesta = visibles + [cola]
        if len("\n".join(propuesta).encode("utf-8")) <= tope:
            return "\n".join(propuesta)
        if not visibles:
            return cola.encode("utf-8")[:tope].decode("utf-8", "ignore")
        visibles.pop()  # la cola crece al contar lo que quitamos


def _calcula(root: str, buzon: str | None, hoy, tope) -> str | None:
    """La proyección pura, con deadline opcional; None = no calculado a tiempo."""
    try:
        if tope is None:  # el dueno todavia no fijo el valor: sin deadline
            return pendientes(root, buzon, today=hoy)
        salida: queue.Queue = queue.Queue(maxsize=1)

        def hacer():
            try:
                salida.put(pendientes(root, buzon, today=hoy))
            except Exception:
                salida.put(None)

        # daemon: un calculo lento nunca retiene la salida del ancla ni el cierre
        # del proceso. Solo hay un hilo por entrega del ancla.
        threading.Thread(target=hacer, daemon=True).start()
        return salida.get(timeout=tope)
    except queue.Empty:
        return None
    except Exception:
        return None


def bloque(root: str, buzon: str | None = None, hoy=None,
           tope=_POR_UMBRALES) -> str:
    """Bloque para el ancla: `pendientes` acotado a 2 KB, o `[pendientes] no calculado`.

    Un solo punto para `relay ancla` y para el despertar: ni el formato ni el
    fallback se duplican. El calculo se hace aqui (bajo deadline) para que el
    ancla nunca bloquee una sesion por una proyeccion lenta.
    """
    if tope is _POR_UMBRALES:
        tope = umbrales.pendientes_tope_s
    texto = _calcula(root, buzon, hoy, tope)
    if texto is None:
        return NO_CALCULADO
    return _recorta("\n".join([ETIQUETA, texto.strip()]))


# CORTE-CAPAS-ENTRADAS: estas dos primitivas bajaron de `cli/relay.py` a board
# (capa 1), que es la capa de quien las pedía. `relay` las reexporta: una sola
# definición, sin copia y sin que board importe a cli.
def pendientes_bloque(proyecto=None, buzon=None, root=None) -> str:
    """Bloque acotado del ancla, con la raíz resuelta en capa 0."""
    from core import turn
    return bloque(root or turn.raiz_pendientes(proyecto), buzon=buzon)


def ancla_con_pendientes(proyecto=None) -> str:
    """El ancla estática más el bloque de pendientes del turno."""
    from core import turn
    buzon = os.environ.get("AGENT_RELAY_BUZON", "").strip() or None
    return turn.ancla_texto(proyecto) + "\n\n" + pendientes_bloque(proyecto, buzon)


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("proyecto", nargs="?", default=None,
                    help="raíz de la gestión (por defecto, el directorio actual)")
    ap.add_argument("--buzon", default=None,
                    help="buzón a proyectar (por defecto, el del rol PO)")
    args = ap.parse_args(argv)
    root = os.path.abspath(args.proyecto) if args.proyecto else os.getcwd()
    sys.stdout.write(pendientes(root, args.buzon))
    return 0


if __name__ == "__main__":
    sys.exit(main())
