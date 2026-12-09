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

import datetime
import os
import re

import core.config as gestion
import core.roles as roles
import core.thresholds as umbrales
from core import rust_puente


def _llamar(carga: dict) -> dict:
    """Pure owner-routing decisions live in `relay notice` (RUST-31)."""
    return rust_puente.llamar("notice", carga)

AL_DUENO_RE = re.compile(r"\[al-due[ñn]o\]", re.IGNORECASE)


def es_pregunta(texto: str | None) -> bool:
    """Único predicado de pregunta: el `?` fuera de código/comillas sí cuenta."""
    return bool(_llamar({"op": "dueno.es_pregunta", "texto": texto})["pregunta"])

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
                entrada = roles.config(cand)["roles"].get("po") or {}
            except Exception:
                continue
            if entrada.get("buzon"):
                return entrada["buzon"]
    buzon = roles.po()
    if not buzon:
        raise ValueError("sin buzón declarado para el rol po: el asistente del dueño no se inventa")
    # Ninguna config declaró buzones: `roles.po()` da el nombre abstracto del
    # rol. El asistente sigue en el buzón compartido de siempre (el de la
    # instalación actual, donde po y técnica coinciden), no en el del rol.
    return roles.buzon_historico()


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


def _referencia(texto: str | None) -> dict | None:
    """Referencia estructurada del texto para el puente; None si no cita nada."""
    try:
        return _llamar({"op": "resuelto.referencia", "texto": texto}).get("referencia")
    except Exception:
        return None  # fail-open: ante duda se avisa


def _evidencia_pr(ref: dict, root: str, memo: dict, red: bool) -> str | None:
    """Evidencia de la PR por el puente (el memo se comparte por pasada)."""
    pr = ref.get("pr") or {}
    salida = _llamar({"op": "resuelto.evidencia_pr", "repo": pr.get("repo") or "",
                      "num": pr.get("num") or 0, "sha": pr.get("sha"),
                      "root": root, "red": red,
                      "memo": {f"{r}#{n}": e for (r, n), e in memo.items()}})
    for clave, estado in (salida.get("memo") or {}).items():
        repo, _, num = clave.rpartition("#")
        try:
            memo[(repo, int(num))] = estado
        except ValueError:
            continue
    return salida.get("evidencia")


def _consultar(ref: dict | None, root: str, memo: dict, red: bool) -> str | None:
    """Evidencia de que el hecho ya se resolvió, o None. Nunca lanza."""
    if not ref:
        return None
    try:
        if "pr" in ref:
            return _evidencia_pr(ref, root, memo, red)
        if ref.get("sha"):
            return _llamar({"op": "resuelto.evidencia_pr", "repo": "",
                            "num": 0, "sha": ref["sha"], "root": root}).get("evidencia")
        if ref.get("ticket"):
            return _llamar({"op": "resuelto.evidencia_ticket",
                            "ticket": ref["ticket"], "root": root}).get("evidencia")
    except Exception:
        return None  # fail-open: sin red, sin cliente, sin repo, sin STATUS
    return None


def _evidencia_curso(ref: dict | None, sent, root: str) -> str | None:
    """Evidencia de que el hecho está en curso, o None (se avisa)."""
    if not ref or sent is None:
        return None
    try:
        from messaging import store  # diferido: store importa este módulo
        desde = datetime.datetime.strptime(str(sent).strip(), store.FMT).timestamp()
    except (AttributeError, ValueError, TypeError):
        return None
    try:
        return _llamar({"op": "resuelto.hecho_curso", "referencia": ref,
                        "root": root, "desde": desde}).get("evidencia")
    except Exception:
        return None  # fail-open: ante duda se avisa


def _marcar(root: str, buzon: str, mensaje, evidencia: str) -> None:
    """Marca el original leído con la nota, sin enviar nada nuevo."""
    if getattr(mensaje, "unread", False):
        import messaging.mailbox as inbox  # diferido: inbox consulta este módulo
        inbox.ack(root, buzon, [mensaje.id], when=f"resuelto: {evidencia}")


def revisar(root: str, pares, *, marcar: bool = True,
            memo: dict | None = None, red: bool = True) -> tuple[list, list]:
    """(vigentes, resueltos) de `pares` = (buzon, mensaje), por el puente.

    Cada mensaje se consulta antes de avisar: si su referencia ya se resolvió,
    no vuelve a enviarse y el original queda leído con la nota. `marcar=False`
    es para proyecciones de solo lectura. Un `memo` compartido limita la red a
    una consulta por PR por pasada.
    """
    memo = memo if isinstance(memo, dict) else {}
    vigentes: list = []
    resueltos: list = []
    for buzon, mensaje in pares:
        ref = _referencia(getattr(mensaje, "text", ""))
        evidencia = _consultar(ref, root, memo, red)
        if not evidencia:
            evidencia = _evidencia_curso(ref, getattr(mensaje, "sent", None), root)
        if evidencia:
            if marcar:
                _marcar(root, buzon, mensaje, evidencia)
            resueltos.append((buzon, mensaje, evidencia))
        else:
            vigentes.append((buzon, mensaje))
    return vigentes, resueltos


def alarma(root: str, corte, today, asis: str,
           memo: dict | None = None) -> tuple[list, list]:
    """ALARMA: [al-dueño] sin [decisión-dueño] que cite su M-NNN pasado
    al_dueno_min (10): UN aviso por corrida al asistente, con la lista
    (uno solo por mensaje)."""
    import messaging.mailbox as inbox  # diferido: inbox importa este módulo
    import messaging.routing as ruteo
    lineas, flags, sin_respuesta = [], [], []
    umbral = inbox.umbrales.leer(root)["al_dueno_min"]
    # AVISO-OBSOLETO-SE-CIERRA: la pregunta cuyo hecho ya se resolvió no se
    # re-avisa; el original queda leído con la nota (fail-open ante duda).
    pendientes, _ = revisar(root, preguntas_pendientes(root, corte), memo=memo)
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
