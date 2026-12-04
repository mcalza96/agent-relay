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
import core.roles as roles
import core.thresholds as umbrales
from core.records import FINAL as RECIBO_FINAL, recibos as leer_recibos  # CORTE-CAPAS-MAILBOX
from messaging import resuelto  # AVISO-OBSOLETO-SE-CIERRA: módulo nuevo del paquete
from core import rust_puente


def _llamar(carga: dict) -> dict:
    """Pure owner-routing decisions live in `relay notice` (RUST-31)."""
    return rust_puente.llamar("notice", carga)

AL_DUENO_RE = re.compile(r"\[al-due[ñn]o\]", re.IGNORECASE)
# AVISOS-VIEJOS: cita de PR en el cuerpo («PR N» o «pr:…#N»).
PR_CITA_RE = re.compile(r"\bPR\s*#?\s*(\d+)\b|\bpr:[^\s]*?#(\d+)\b", re.IGNORECASE)
# OBLIGACION-ABIERTA: pregunta en [encargo]/[decisión] del asistente a un PM.
# PREGUNTA_RE es solo el token (`?` suelto o «dime cuál»); el único predicado es
# `es_pregunta`: enmascara código/comillas y el `??` de git status antes de buscar.
PREGUNTA_RE = re.compile(r"\?|dime cu[aá]l", re.IGNORECASE)
_CODIGO_RE = re.compile(
    r"```.*?```|`[^`\n]*`|\"[^\"\n]*\"|'[^'\n]*'|“[^”\n]*”|«[^»\n]*»", re.DOTALL)
_GIT_STATUS_RE = re.compile(r"\?\?")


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


def recibos_cerrados(root: str) -> frozenset[str]:
    """Tickets con salida observable en el recibo (lector único de la cola)."""
    return frozenset(str(d["ticket"]) for _, d, _ in leer_recibos(root)
                     if d.get("ticket") and d.get("status") in RECIBO_FINAL)


def responde(sender: str, root: str) -> bool:
    """EXIGENTE-IDENTIDAD: ¿`sender` es una identidad que puede responder?

    Un [bloqueo] solo obliga si lo firma alguien con buzón que responda: el
    PO o una línea PM (`roles.es_pm`), el asistente del dueño o un `dev-*`.
    Cualquier otra firma es de sistema para la exigencia, aunque no esté en
    `store.SISTEMA` (lista cerrada que rige despierta, ruteo y sufijos).
    """
    return (roles.es_pm(sender, root) or sender == asistente(root)
            or sender.startswith("dev-"))


def exigente(m, root: str, pm: str, mergeadas: set[int],
             cerrados: frozenset[str]) -> bool:
    """OBLIGACION-ABIERTA: exige acción hasta una salida observable; el ack no cierra.

    [bloqueo] solo de una identidad que responde (EXIGENTE-IDENTIDAD);
    [decisión-dueño] solo de un PM (la del asistente es respuesta ya dada,
    regresión #797); [encargo]/[decisión] con pregunta del asistente a un PM.
    """
    import messaging.mailbox as inbox  # diferido: inbox importa este módulo
    if m.sender in inbox.SISTEMA or cita_pr_mergeada(m.text, mergeadas):
        return False
    et = etiqueta(m)
    if et == "bloqueo":
        # EXIGENTE-IDENTIDAD: la firma de un proceso (`relay`, `vigia`, el que
        # venga) no abre una obligación: el ack o la resolución lo cierra. No
        # se agrega remitente a SISTEMA: esa lista sigue siendo la de ruteo.
        if not responde(m.sender, root):
            return False
        # AVISOS-SOLO-CON-ACCION: el [bloqueo] informativo que un PM dejó en el
        # buzón del PO sin '?' no pide nada (cubre los ya enviados). El de un
        # dev a su PM y los de sistema no cambian.
        if (pm == roles.po(root) and roles.es_pm(m.sender, root)
                and not es_pregunta(m.text)):
            return False
        return not any(t in (m.text or "") for t in cerrados)
    if et == "decision":  # enmienda 1 (#802): `exige` es la única fuente
        return (roles.es_pm(m.sender, root) and exige(root, m) is not None
                and m.sender != roles.po(root))
    return bool(re.match(r"\s*\[(encargo|decisi[oó]n)\](?:\s|$)", m.text or "", re.I)
                and roles.es_pm(pm, root) and m.sender == asistente(root)
                and es_pregunta(m.text))


def clase_de(m) -> str:
    """Etiqueta legible del pendiente en las líneas y el resumen."""
    et = etiqueta(m)
    return str(_llamar({"op": "dueno.clase", "etiqueta": et})["clase"])


def exige(root: str, m) -> str | None:
    """Etiqueta si `m` exige respuesta; la `[decisión-dueño]` del asistente no.

    DECISION-ASISTENTE-CIERRA (dueño 2026-11-29 «Corrige el bug»): el asistente
    es quien responde las decisiones; la `[decisión-dueño]` que él escribe a un
    PM transmite la decisión ya tomada, no pregunta, y el ack la cierra. Antes,
    cada una quedaba pendiente hasta una cita y volvía escalada a su autor.
    """
    tipo = etiqueta(m)
    if tipo != "decision":
        return tipo
    try:
        escribe = m.sender == asistente(root)
    except ValueError:  # sin asistente resoluble: se mantiene la exigencia
        return tipo
    return _llamar({"op": "dueno.exige", "etiqueta": tipo,
                    "escribe_asistente": escribe}).get("etiqueta")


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


def cita_pr_mergeada(texto: str | None, mergeadas: set[int]) -> bool:
    """¿Cita el mensaje una PR mergeada en el registro local?"""
    if not mergeadas:
        return False
    citas = {int(n) for par in PR_CITA_RE.findall(texto or "") for n in par if n}
    return bool(citas & mergeadas)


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


def ya_escalado(root: str, asis: str, pm: str, m) -> bool:
    """El resumen de pendientes para este par buzón+ID ya se envió (sin duplicar)."""
    return _ya_enviado(root, asis, pm, m, f"escalar a {roles.tecnica(root)}")


def ya_avisada(root: str, asis: str, pm: str, m) -> bool:
    """El aviso de pregunta sin respuesta para este par ya se envió (uno solo)."""
    return _ya_enviado(root, asis, pm, m, "pregunta al dueño sin respuesta")


def ya_escalado_dueno(root: str, asis: str, pm: str, m) -> bool:
    """El [al-dueño] por este par buzón+M-NNN ya se emitió (uno solo)."""
    return _ya_enviado(root, asis, pm, m, "obligación vencida")


def escala(root: str, pendientes: list, today, asis: str,
           memo: dict | None = None) -> tuple[list, list]:
    """ESCALA-DUENO: pendientes pasados dp_po_tecnica_min sin respuesta van al
    asistente en UN solo resumen por corrida, con la lista (sin duplicar:
    cada par buzón+ID ya avisado no se reenvía)."""
    import messaging.mailbox as inbox  # diferido: inbox importa este módulo
    import messaging.routing as ruteo
    lineas, flags, nuevos = [], [], []
    umbral = inbox.umbrales.leer(root).get("dp_po_tecnica_min", 60)
    # AVISO-OBSOLETO-SE-CIERRA: un hecho ya resuelto no se escala; su original
    # queda leído con la nota, sin mensaje nuevo (fail-open si la consulta falla).
    pendientes, _ = resuelto.revisar(root, pendientes, memo=memo)
    for pm, m in pendientes:
        age = inbox.age_hours(m.sent, today)
        hace = f"hace {age:.0f} h" if age is not None else "fecha ilegible"
        clase = clase_de(m)
        lineas.append(f"{clase} pendiente: {pm} {m.id} de {m.sender} {hace}: {m.text}")
        flags.append(f"{pm}: {clase} {m.id} pendiente {hace}")
        if age is not None and age * 60 >= umbral:
            ya = ya_escalado_dueno(root, asis, pm, m) if pm == asis \
                else ya_escalado(root, asis, pm, m)
            if not ya:
                nuevos.append((pm, m, clase, hace))
    if nuevos:
        # OBLIGACION-ABIERTA: el obligado es el asistente → canal al-dueño
        # (clase que ordena el push), no un [encargo] a su propio buzón.
        propios = [(pm, m, clase, hace) for pm, m, clase, hace in nuevos if pm == asis]
        for _pm, m, _clase, hace in propios:
            ruteo.enviar(root, "al-dueno", "check",
                         f"[al-dueño] obligación vencida: {asis} {m.id} de {m.sender} {hace}: {m.text}")
            flags.append(f"{asis}: obligación {m.id} escalada al dueño")
        # R5 (fix 3): UN resumen por corrida hacia el asistente, con la lista.
        ajenos = [(pm, m, clase, hace) for pm, m, clase, hace in nuevos if pm != asis]
        if ajenos:
            detalle = "; ".join(
                f"{pm} {m.id} ({clase} de {m.sender} {hace}): {m.text}"
                for pm, m, clase, hace in ajenos)
            ruteo.enviar(root, "al-dueno", "check",
                         f"[encargo] escalar a {roles.tecnica(root)}: {len(ajenos)} pendientes sin respuesta: {detalle}")
            flags.append(f"{asis}: resumen {len(ajenos)} pendientes escalados")
    return lineas, flags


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
