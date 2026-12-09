"""Preguntas al dueño: entrega al asistente, alarma y modo asistente.

ASISTENTE-DUENO (dueño 2026-11-23, afinado 2026-11-27): una sola fuente para el
buzón del asistente (`asistente_dueno` en .agent-relay/local.toml, default el rol PO); la etiqueta
`[al-dueño]` llega siempre a ese buzón; `check` le avisa pasado
`al_dueno_min` (10) sin `[decisión-dueño]` que cite; y su despertar entrega
la instrucción del canal directo. Núcleo puro: stdlib más
gestion/umbrales; `inbox` solo por import diferido (como `pr_watch` en
`inbox._oportunidades`), así que `inbox` puede importar este módulo.
"""
from __future__ import annotations

import os
import re

import core.config as gestion
from core.records import recibos as leer_recibos  # CORTE-CAPAS-MAILBOX
from messaging import resuelto  # AVISO-OBSOLETO-SE-CIERRA: módulo nuevo del paquete
from core import rust_puente


def _llamar(carga: dict) -> dict:
    """Pure owner-routing decisions live in `relay notice` (RUST-31)."""
    return rust_puente.llamar("notice", carga)

AL_DUENO_RE = re.compile(r"\[al-due[ñn]o\]", re.IGNORECASE)


def es_pregunta(texto: str | None) -> bool:
    """Único predicado de pregunta: el `?` fuera de código/comillas sí cuenta."""
    return bool(_llamar({"op": "dueno.es_pregunta", "texto": texto})["pregunta"])

_MERGEADAS_CACHE: dict = {}


def etiqueta(m) -> str | None:
    """Etiqueta inicial del mensaje ([decisión-dueño]/[bloqueo]), o None si no exige.

    AVISOS-VIEJOS: la etiqueta es el prefijo (`re.match` tras espacios): citada
    en el cuerpo no cuenta. Un solo punto: toda clasificación de pendiente pasa
    por aquí (inbox._decisiones_pendientes y este módulo).
    """
    mm = _llamar({"op": "dueno.etiqueta", "texto": m.text}).get("etiqueta")
    if mm == "decisión":
        return "decision"
    return mm if mm == "bloqueo" else None


def prs_mergeadas(root: str) -> set[int]:
    """PRs mergeadas según el registro local, sin red nueva.

    AVISOS-VIEJOS: un recibo `closed` con PR es una entrega integrada por el
    flujo único; si el dato no está en local, se escala como hoy. Caché por
    firmas de mtime: el barrido la pide una vez por mensaje.
    """
    recibos = list(leer_recibos(root))
    try:
        firmas = sorted((str(path), path.stat().st_mtime) for _, _, path in recibos)
    except OSError:
        firmas = []
    cache = _MERGEADAS_CACHE.get(root)
    if cache is not None and cache[0] == firmas:
        return cache[1]
    mergeadas = {d["pr"] for _, d, _ in recibos
                 if d.get("status") == "closed" and isinstance(d.get("pr"), int)
                 and not isinstance(d.get("pr"), bool)}
    _MERGEADAS_CACHE[root] = (firmas, mergeadas)
    return mergeadas


def asistente(root: str) -> str:
    """Buzón del asistente del dueño: `asistente_dueno`, o el buzón del rol PO.

    Una sola fuente. Se busca la clave subiendo desde el buzón y luego en
    el cwd (el checkout desde donde corre el comando); la primera que la
    declare gana. Sin la clave manda el `[roles.po].buzon` declarado más
    cercano; si ninguna config lo declara, se mantiene el buzón compartido
    histórico (el de la instalación actual, donde po y técnica coinciden).

    Decisión del dueño (2026-11-27): al separar el buzón técnico, los
    `[al-dueño]` siguen en el asistente del dueño. Antes se caía en
    `roles.tecnica(root)` y se habrían ido a la sesión técnica. Sin PO
    resoluble falla cerrado: nunca se inventa un buzón.
    """
    from messaging import store as origen  # perezoso: store importa este módulo
    candidatos = []
    if gestion is not None:
        d = os.path.abspath(root)
        while True:
            candidatos.append(d)
            padre = os.path.dirname(d)
            if padre == d:
                break
            d = padre
        cwd = os.path.abspath(os.getcwd())
        if cwd not in candidatos:
            candidatos.append(cwd)
        for cand in candidatos:
            try:
                valor = gestion.asistente_dueno(cand)
            except Exception:
                continue
            if valor:
                return valor
        # Sin clave: solo un `buzon` DECLARADO para po cuenta; las config que
        # nombran el rol sin buzón (p. ej. la del repo) no inventan destino.
        for cand in candidatos:
            try:
                entrada = origen.roles_vigentes_de(cand).get("po") or {}
            except Exception:
                continue
            if entrada.get("buzon"):
                return entrada["buzon"]
    buzon = origen.po_buzon()
    if not buzon:
        raise ValueError("sin buzón declarado para el rol po: el asistente del dueño no se inventa")
    # Ninguna config declaró buzones: `po_buzon()` da el nombre abstracto del
    # rol. El asistente sigue en el buzón compartido de siempre (el de la
    # instalación actual, donde po y técnica coinciden), no en el del rol.
    return origen.BUZON_TECNICO_HISTORICO


def instruccion(root: str, pm: str, noleidos: list) -> str | None:
    """Modo asistente: si el buzón es el del asistente y tiene [al-dueño]
    sin leer, la instrucción explícita de llevar la pregunta al dueño ahora
    por el canal directo de su harness, con el M-NNN y las opciones."""
    if pm != asistente(root):
        return None
    pares = [(m.id, m.text) for m in noleidos]
    return _llamar({"op": "dueno.instruccion", "asistente": pm, "pm": pm,
                    "noleidos": pares}).get("texto")


def preguntas_pendientes(root: str, corte) -> list:
    """[al-dueño] sin un [decisión-dueño] que cite su M-NNN.

    La pregunta exige y solo la respuesta del dueño la levanta (el
    asistente pregunta y vuelve con [decisión-dueño], como hoy). Cita
    «PM-a M-1» o ID en buzón propio/del remitente, con la misma regla de
    posterioridad que `_decisiones_pendientes`; solo cuenta el
    [decisión-dueño], de cualquier remitente fuera del sistema. Solo
    desde el corte.
    """
    import messaging.mailbox as inbox  # diferido: inbox importa este módulo
    todas = [(pm, m) for pm in inbox.mailboxes(root)
             for m in inbox.messages(root, pm)]
    orden = {(pm, m.id): i for i, (pm, m) in enumerate(todas)}
    exigentes = [(pm, m) for pm, m in todas
                 if m.sender not in inbox.SISTEMA
                 and AL_DUENO_RE.search(m.text)
                 and inbox._desde_corte(m, corte)]
    pendientes = []
    for pm, m in exigentes:
        pat_id = re.compile(r"\b" + re.escape(m.id) + r"\b")
        pat_buzon_id = re.compile(r"\b" + re.escape(pm) + r"\s+" + re.escape(m.id) + r"\b")
        respondida = any(
            (pm2, m2) != (pm, m) and etiqueta(m2) == "decision"
            and m2.sender not in inbox.SISTEMA and pat_id.search(m2.text)
            and (pat_buzon_id.search(m2.text) or pm2 in (pm, m.sender))
            and inbox._posterior(pm2, m2, pm, m, orden)
            for pm2, m2 in todas)
        if not respondida:
            pendientes.append((pm, m))
    return pendientes


def _ya_enviado(root: str, asis: str, pm: str, m, marca: str) -> bool:
    """El aviso del asistente con `marca` para este par buzón+ID ya se envió."""
    import messaging.mailbox as inbox  # diferido: inbox importa este módulo
    pat = re.compile(r"\b" + re.escape(pm) + r"\s+" + re.escape(m.id) + r"\b")
    return any(x.sender == "check" and marca in x.text and pat.search(x.text)
               for x in inbox.messages(root, asis))


def ya_avisada(root: str, asis: str, pm: str, m) -> bool:
    """El aviso de pregunta sin respuesta para este par ya se envió (uno solo)."""
    return _ya_enviado(root, asis, pm, m, "pregunta al dueño sin respuesta")


def alarma(root: str, corte, today, asis: str,
           memo: dict | None = None) -> tuple[list, list]:
    """ALARMA: [al-dueño] sin [decisión-dueño] que cite su M-NNN pasado
    al_dueno_min (10): UN aviso por corrida al asistente, con la lista
    (uno solo por mensaje)."""
    import messaging.mailbox as inbox  # diferido: inbox importa este módulo
    import messaging.routing as ruteo
    from messaging import store as origen  # diferido: store importa este módulo
    lineas, flags, sin_respuesta = [], [], []
    # Default de relay-config::Topes; el binario siempre lo trae, salvo fail-open.
    umbral = origen.topes_de(root).get("al_dueno_min", 10)
    # AVISO-OBSOLETO-SE-CIERRA: la pregunta cuyo hecho ya se resolvió no se
    # re-avisa; el original queda leído con la nota (fail-open ante duda).
    pendientes, _ = resuelto.revisar(root, preguntas_pendientes(root, corte), memo=memo)
    for pm, m in pendientes:
        age = inbox.age_hours(m.sent, today)
        hace = f"hace {age * 60:.0f} min" if age is not None else "fecha ilegible"
        lineas.append(f"pregunta pendiente: {pm} {m.id} de {m.sender} {hace}: {m.text}")
        flags.append(f"{pm}: pregunta {m.id} pendiente {hace}")
        if age is not None and age * 60 >= umbral and not ya_avisada(root, asis, pm, m):
            sin_respuesta.append((pm, m, hace))
    if sin_respuesta:
        detalle = "; ".join(
            f"{pm} {m.id} (pregunta de {m.sender} {hace}): {m.text}"
            for pm, m, hace in sin_respuesta)
        ruteo.enviar(root, "al-dueno", "check",
                     f"[encargo] pregunta al dueño sin respuesta: {detalle}")
        flags.append(f"{asis}: aviso {len(sin_respuesta)} preguntas sin respuesta")
    return lineas, flags
