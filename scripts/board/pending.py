#!/usr/bin/env python3
"""Proyección de solo lectura de lo pendiente (PENDIENTES-PROYECCION, D2).

Puente fino (RUST-70): `pendientes(root, buzon)` muestra lo que el código ya
deriva, para el PO o para un PM, sin escribir nada. El puente junta recibos,
gates, planes y correo; la composición de los ítems y cada bloque de texto los
decide el binario (`relay status --payload-json`, ops `pendientes.*`).
Patrón `board/launchable.py::_respuesta`: aquí no se filtra ni se formatea.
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
from core import rust_puente as _puente  # noqa: E402 RUST-70: la proyección decide en el binario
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


_SUBCOMANDO = "status"


def _respuesta(op: str, carga: dict) -> dict:
    """Una decisión del binario: serializa, llama y deserializa (sin lógica).

    Patrón `board/launchable.py::_respuesta`: el puente junta archivos,
    recibos y hechos de git; el binario decide. `{"ok": false, ...}` no ocurre
    en estas ops: el corte inválido cae al hoy, como antes.
    """
    carga = dict(carga)
    carga["op"] = op
    return _puente.llamar(_SUBCOMANDO, carga)


def _corte(estado: dict, today: datetime.datetime) -> datetime.datetime:
    """Corte ya guardado, o hoy: sin fijarlo en el estado (eso lo hace el aviso)."""
    raw = estado.get("corte_arranque") if isinstance(estado, dict) else None
    hoy_txt = today.strftime(inbox.FMT)
    corte = _respuesta("pendientes.corte",
                       {"corte_raw": raw if isinstance(raw, str) else None,
                        "hoy": hoy_txt})["corte"]
    if corte == hoy_txt:
        return today
    return datetime.datetime.strptime(corte, inbox.FMT)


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
    lanz_carga = []
    for item in lanz:
        t = item["ticket"]
        lanz_carga.append({"ticket": t, "pm": item["pm"], "motivo": item.get("motivo"),
                           "linea": item.get("linea"), "epic": por_ticket[t][0][0],
                           "archivos": list(item["files"]),
                           "orden_drop": _orden_drop(gestion, t)})
    firmas_carga = []
    for firma in firmas_pendientes(root, today, umbral=umbral_espera, abiertas=abiertas):
        texto, etiqueta = firma["texto"], firma["etiqueta"]
        datos = firma["datos"]
        pr = datos.get("pr")
        objeto = (f"{datos.get('pr_repo') or 'repo'}#{pr}" if pr is not None
                  else etiqueta)
        head = datos.get("pr_head") or ""
        omitir = (texto.startswith("espera:") and "sin merge" in texto
                  and ya_enviado is not None and ya_enviado("firma", objeto, head))
        firmas_carga.append({"texto": texto, "etiqueta": etiqueta,
                             "pm": firma.get("pm") or "", "objeto": objeto,
                             "head": head, "omitir": bool(omitir)})
    actuales = {ticket: (epic, "|".join(celdas)) for epic, ticket, celdas in filas}
    vigilados_carga = []
    vistos = estado.get("vigilancia")
    if isinstance(vistos, dict):
        for ticket, reg in sorted(vistos.items()):
            if not isinstance(reg, dict):
                continue
            actual = actuales.get(ticket)
            if actual is None:
                continue
            p = previo.get(ticket, (False, False))
            vigilados_carga.append({"ticket": ticket, "epic": actual[0],
                                    "hash_actual": actual[1],
                                    "hash_reg": reg.get("hash") or "",
                                    "previo_po": bool(p[0]), "previo_tecnico": bool(p[1]),
                                    "quieto": reposo.minutos_despierto(reg["visto"], ahora),
                                    "asistente": al_dueno.asistente(root)})
    trabas_carga = []
    for item in lanz:
        t = item["ticket"]
        epic, celdas = por_ticket[t][0]
        deps = _deps_fila(celdas, t)
        for d in deps:
            estados = sorted({_estado(c).strip() for _, c in por_ticket[d]}) if d in por_ticket else []
            trabas_carga.append({"ticket": t, "epic": epic, "dep": d,
                                 "estados_dep": estados,
                                 "en_tablero": d in por_ticket, "cerrada": d in cerrados,
                                 "resto_deps": [x for x in deps if x != d],
                                 "gestion": gestion, "orden_drop": _orden_drop(gestion, t)})
    respuesta = _respuesta("pendientes.oportunidades",
                           {"root": root, "lanz": lanz_carga, "firmas": firmas_carga,
                            "vigilados": vigilados_carga, "trabas": trabas_carga})
    items = [(e["texto"], e["etiqueta"]) for e in respuesta["items"]]
    rutas = [{"clave": r["clave"], "pm": r["pm"], "objeto": r["objeto"],
              "head": r["head"], "categoria": r["categoria"]}
             for r in respuesta["rutas"]]
    return items, quietas, flags_q, rutas


def oportunidades_lineas(items: list[tuple[str, str]], quietas: list[tuple]) -> list[str]:
    """Texto de los ítems de oportunidades, igual para aviso y proyección.

    Puente fino (RUST-70): el texto lo compone el binario; aquí no se formatea.
    """
    return _respuesta("pendientes.lineas",
                      {"items": [{"texto": texto, "etiqueta": etiqueta}
                                 for texto, etiqueta in items],
                       "quietas": [list(q) for q in quietas]})["lineas"]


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
    carga = [ {"id": p.get("id") or "", "tipo": p.get("tipo") or "",
               "clase": p.get("clase"), "quien": p.get("quien"),
               "estado": p.get("estado") or "",
               "encolado_ts": p.get("encolado_ts"), "encolado": p.get("encolado"),
               "pr": p.get("pr"), "ticket": p.get("ticket"), "seq": p.get("seq")}
              for p in pedidos if isinstance(p, dict)]
    return _respuesta("pendientes.cola_gates",
                      {"pedidos": carga, "gestion": True,
                       "ahora": today.timestamp()})["lineas"]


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
        lineas.append(_respuesta("pendientes.linea_plan",
                                 {"nombre": os.path.basename(ruta),
                                  "main": av["main"], "total": av["total"],
                                  "sigue": av["sigue"],
                                  "motivo": av["motivo"]})["linea"])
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
    """Filas no cerradas con su motivo, entregas abiertas y no leídos del PM.

    Puente fino (RUST-70): el puente junta filas, entregas y correo; cada
    línea la compone el binario.
    """
    lanz = (lanzables.lanzables(gestion) if gestion else [])
    mias = [{"ticket": f["ticket"], "archivos": list(f.get("files") or []),
             "motivo": f.get("motivo")}
            for f in lanz if f.get("pm") == buzon]
    abiertas = [{"pid": pid, "estado": datos.get("status") or "",
                 "ticket": ticket or "", "linea": datos.get("linea") or ""}
                for pid, _path, datos, _pm, ticket in _entregas_abiertas(root)
                if _pm == buzon]
    # R2: los encargos no se filtran nunca. Un sha en main en un [encargo]
    # no significa que el encargo esté resuelto: sigue en el hook del PM.
    no_leidos = [{"id": m.id, "remitente": m.sender, "texto": m.text}
                 for m in inbox.messages(root, buzon) if m.unread]
    return _respuesta("pendientes.pm",
                      {"buzon": buzon, "mias": mias, "abiertas": abiertas,
                       "no_leidos": no_leidos})["lineas"]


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
    """Cabeza del texto recortada por BYTES; la cola dice cuántas líneas faltan.

    Puente fino (RUST-70): el corte lo hace el binario; aquí no se mide.
    """
    return _respuesta("pendientes.recorta", {"texto": texto, "tope": tope})["texto"]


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
