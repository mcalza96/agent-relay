#!/usr/bin/env python3
"""RUTEO-POR-CLASE: tabla única de clase -> rol destinatario -> modo.

Ningún emisor decide a qué buzón escribe: declara la clase y esta tabla decide.
La documentación de la tabla vive en `references/inbox.md`; la lógica, solo aquí.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import sys
import time
from pathlib import Path

# Una sola fila por clase: (rol, modo). `firma` se resuelve con `aprobaciones.politica`.
TABLA = {
    "firma": ("firma", "buzon-despierta"),
    "autorizacion": ("tecnica", "buzon-despierta"),
    "decision": ("po", "buzon-despierta"),
    "al-dueno": ("al-dueno", "buzon-despierta"),
    "tecnico": ("pm", "buzon-despierta"),
    "resultado": ("pm", "buzon-silencioso"),
    "estado": ("po", "consultable"),
    # FLUJO-BLOQUEO-SOLO-PM: el [bloqueo] del dev llega solo a su PM (el
    # `--to` original). Un bloqueo de sistema sin PM resoluble cae al
    # asistente por `al-dueno` (fail-closed en `enviar`), nunca al PO.
    "bloqueo": ("pm", "buzon-despierta"),
}
CLASES = frozenset(TABLA)
MODOS = frozenset({"buzon-despierta", "buzon-silencioso", "consultable"})
_MARCA = re.compile(r"\{clase:([a-z-]+)\}$")

# UN-MENSAJE-POR-HECHO: la clave (clase, objeto, head) vive en un índice, no en
# el texto: los avisos tienen tope de 300 caracteres y la marca de clase va al final.
_INDICE = ".hechos.jsonl"
_ETIQUETA = re.compile(r"^\[([^\]]+)\]")
_CITA = re.compile(r"\bM-\d+\b")
_PIDE = frozenset("encargo|decision|decisión|decisión-dueño|bloqueo|al-dueño".split("|"))
_RESponde = _PIDE - {"al-dueño"}
_RECHAZO_PM_PO = (
    "un PM no puede escribir {etiqueta} al buzón con rol po ({buzon}): "
    "usa `relay estado` para informar estado, `status.py` para el avance del ticket, "
    "`inbox send --pide …` para pedir una autorización (AUTORIZACION-TIPADA), "
    "o `[decisión]` citando el `M-NNN` si respondes a una pregunta del PO"
)
_RECHAZO_FIRMA_DUP = "registrar-pr ya avisó al PO para {objeto}@{head}: no pidas su firma de nuevo"
# PM-RUIDO: la firma duplicada nombra la PR canónica o «PR #N, head <sha>».
_PR_TOKEN = re.compile(r"\[pr:(?P<repo>[^\]#]+)#(?P<num>\d+)(?:@(?P<sha>[0-9a-fA-F]{7,40}))?\]")
_PR_HEAD = re.compile(r"\bPR\s*#(?P<num>\d+)(?:\W+head\s+(?P<sha>[0-9a-fA-F]{7,40}))?", re.I)
_PIDE_FIRMA = re.compile(r"(?i)(queda a tu firma|necesita tu firma|por favor firm|firma la PR|firmar la PR|tu firma)")


from core import rust_puente


def _llamar(carga: dict) -> dict:
    """Pure routing decisions live in `relay notice` (RUST-31)."""
    return rust_puente.llamar("notice", carga)


def validar_clase(clase: str) -> None:
    """Clase fuera de la tabla: ValueError, antes de escribir nada."""
    if clase not in TABLA:
        raise ValueError(f"clase de ruteo desconocida {clase!r}; usa una de {sorted(CLASES)}")
    # The table is the contract; the binary owns the decision (RUST-31).
    if "error" in _llamar({"op": "ruteo.validar", "clase": clase}):
        raise ValueError(f"clase de ruteo desconocida {clase!r}; usa una de {sorted(CLASES)}")


def modo_de(clase: str) -> str:
    salida = _llamar({"op": "ruteo.modo", "clase": clase})
    if "error" in salida:
        raise ValueError(f"clase de ruteo desconocida {clase!r}; usa una de {sorted(CLASES)}")
    return salida["modo"]


def despierta_por_modo(clase: str | None) -> bool:
    """Única regla de despertar para remitentes de sistema: el modo de la clase.

    La etiqueta no interviene. Una clase sin fila en la tabla no despierta
    (fail-closed): el emisor debe declarar una clase conocida para abrir un turno.
    """
    return bool(_llamar({"op": "ruteo.despierta", "clase": clase})["despierta"])


def _etiqueta(texto: str) -> str:
    m = _ETIQUETA.match(texto or "")
    return m.group(1).lower() if m else ""


def validar_entrada(root: str, to: str, sender: str, texto: str) -> None:
    """UN-MENSAJE-POR-HECHO: al buzón con rol po, un PM solo escribe lo que pide.

    La aplicación ocurre en `inbox.send` (único camino); la regla vive aquí.
    PO→PM, PM→PM, dev→PM y los remitentes de sistema siguen como antes.
    """
    import messaging.mailbox as inbox
    import core.roles as roles
    # `PO` es alias del buzón del rol: se compara la ruta resuelta, no el nombre.
    if os.path.abspath(inbox.path_of(root, to)) != os.path.abspath(
            inbox.path_of(root, roles.po(root))):
        return
    if (sender in (to, roles.po(root), roles.PO_POR_DEFECTO)
            or sender in inbox.SISTEMA or not roles.es_pm(sender, root)):
        return
    if aviso := _aviso_firma_vigente(root, texto):
        raise ValueError(_RECHAZO_FIRMA_DUP.format(objeto=aviso[0], head=aviso[1][:12]))
    etiqueta = _etiqueta(texto)
    if etiqueta in _PIDE:
        return
    if etiqueta == "respuesta" and any(
            _pedido_abierto(root, sender, c) for c in _CITA.findall(texto or "")):
        return
    raise ValueError(_RECHAZO_PM_PO.format(
        etiqueta=f"[{etiqueta}]" if etiqueta else "sin etiqueta", buzon=to))


def _pedido_abierto(root: str, pm: str, mid: str) -> bool:
    """`mid` es un pedido del PO a `pm` que pide respuesta: sin leer, o un
    `[encargo]` cuya obligación sigue abierta (T1e). Leer o ackear un encargo
    no lo cierra; solo el `--re`, que por eso tiene que poder pasar después."""
    if _encargo_abierto(root, pm, mid):
        return True
    import messaging.mailbox as inbox
    import core.roles as roles
    po = roles.po(root)
    return any(m.id == mid and m.sender == po and m.unread
               and _etiqueta(m.text) in _RESponde
               for m in inbox.messages(root, pm))


def _encargo_abierto(root: str, pm: str, mid: str) -> bool:
    """La obligación T1e de `mid` debida por `pm` sigue abierta en `eventos.db`."""
    import sqlite3
    from core.paths import eventos_db
    ruta = eventos_db(root)
    if not os.path.isfile(ruta):
        return False
    try:
        with sqlite3.connect(f"file:{ruta}?mode=ro", uri=True, timeout=5) as db:
            fila = db.execute("SELECT 1 FROM encargos WHERE para = ? AND id = ?"
                              " AND cerrada_ts IS NULL", (pm, mid)).fetchone()
    except sqlite3.Error:
        return False
    return fila is not None


def _aviso_firma_vigente(root: str, texto: str) -> tuple[str, str] | None:
    """(objeto, head) del aviso de `registrar-pr` aún sin leer, o None.

    Reusa la clave pr/head de `.hechos.jsonl` (la misma que `_aviso_pr_ya_emitido`
    y `registrar-pr`): sin red y fail-open, ante duda pasa como hoy. Solo cierra
    un aviso vigente; si ya fue leído o no existe, la firma se pide como antes.
    """
    if not _PIDE_FIRMA.search(texto or ""):
        return None
    refs: list[tuple[str, str | None]] = []
    if m := _PR_TOKEN.search(texto or ""):
        refs.append((f"{m.group('repo')}#{m.group('num')}", m.group("sha")))
    for m in _PR_HEAD.finditer(texto or ""):
        refs.append((f"#{m.group('num')}", m.group("sha")))
    if not refs:
        return None
    try:
        hechos = _leer_hechos(root)
    except Exception:
        return None
    import messaging.mailbox as inbox
    for objeto, head in refs:
        if not head:
            continue
        for fila in hechos:
            if fila.get("clase") != "firma":
                continue
            objeto_aviso, head_aviso = str(fila.get("objeto") or ""), str(fila.get("head") or "")
            if objeto_aviso != objeto and not (objeto.startswith("#")
                                               and objeto_aviso.endswith(objeto)):
                continue
            if head.lower() != head_aviso.lower() and not (
                    head_aviso.lower().startswith(head.lower())
                    or head.lower().startswith(head_aviso.lower())):
                continue
            buzon, mid = fila.get("buzon"), fila.get("mid")
            if buzon and mid and any(m.id == mid and m.unread
                                     for m in inbox.messages(root, buzon)):
                return objeto_aviso, head_aviso
    return None


def _leer_hechos(root: str) -> list[dict]:
    """El índice de hechos ya enviados (sobrevive a archivar el buzón)."""
    try:
        lineas = Path(root, _INDICE).read_text(encoding="utf-8").splitlines()
    except OSError:
        return []
    filas = []
    for linea in lineas:
        try:
            fila = json.loads(linea)
        except ValueError:
            continue
        if isinstance(fila, dict):
            filas.append(fila)
    return filas


def hecho_enviado(root: str, clase: str, objeto, head) -> bool:
    """Whether that class already went out for (object, head). Fail-open: False on doubt."""
    try:
        filas = _leer_hechos(root)
    except Exception:
        return False
    return any(f.get("clase") == clase and f.get("objeto") == str(objeto)
               and f.get("head") == str(head) for f in filas)


# BLOQUEO-AL-DECISOR: un [bloqueo] de dev que cita un tipo con decisor
# técnico se copia a ese buzón; el PM recibe el original como siempre y el
# PO no recibe nada por esta vía (FLUJO-BLOQUEO-SOLO-PM: el fan-out excluye
# el buzón del PO; si `tecnica` y `po` comparten buzón no hay copia y el PM
# escala a diseño con mensaje propio). La marca distingue la copia para que
# esta misma regla no vuelva a copiar la copia.
_COPIA = "(copia BLOQUEO-AL-DECISOR)"
_DEV = re.compile(r"^dev-")
_BLOQUEO = re.compile(r"^\[bloqueo\]", re.I)


def _tipos_autorizados_en(texto: str) -> list[str]:
    """Tipos de `autorizacion.TIPOS` presentes, sin segunda tabla de destinos."""
    salida = _llamar({"op": "autorizacion.tipos"})
    tipos = salida.get("tipos") or []
    marcada = _llamar({"op": "autorizacion.parse", "texto": texto}).get("marca")
    if marcada and marcada.get("tipo") in tipos:
        return [marcada["tipo"]]
    patron = re.compile(r"\b(?:" + "|".join(re.escape(t) for t in tipos)
                        + r")\b", re.I)
    return list(dict.fromkeys(m.group(0).lower() for m in patron.finditer(texto or "")))


def _copiar_bloqueo_al_decisor(root: str, to: str, sender: str, texto: str,
                               orig_mid: str | None = None,
                               orig_buzon: str | None = None) -> None:
    """Copia con clave al que decide; un [bloqueo] sin pedido no se copia.

    La copia guarda el buzón + ID del original `(orig <buzon> <M-NNN>)` para que
    una respuesta que cite a cualquiera de los dos cierre ambos (M-2924). La
    marca `_COPIA` sigue distinguiendo la copia para no re-copiarla. El
    `orig_*` lo pasa `store.send` con el MID ya asignado; sin él no hay marca.

    El buzón del PO nunca decide: queda fuera del fan-out aunque declare
    `autoriza:<tipo>` (en la gestión real `tecnica` y `po` comparten buzón).
    Sin decisor distinto del PO no hay copia; el original del PM no se pierde
    y el PM escala a diseño con mensaje propio.
    """
    if _COPIA in texto or not _DEV.match(sender or "") or not _BLOQUEO.match(texto or ""):
        return
    tipos = _tipos_autorizados_en(texto)
    if not tipos:
        return
    import core.roles as roles
    po = roles.po(root)
    plano = " ".join(texto.split())
    head = hashlib.sha256(plano.encode("utf-8")).hexdigest()[:16]
    marca_origen = f" (orig {orig_buzon} {orig_mid})" if orig_mid and orig_buzon else ""
    for tipo in tipos:
        for decisor in roles.roles_con_autoriza(f"autoriza:{tipo}", root):
            if decisor == to or decisor == po:
                continue
            if _copia_ya_enviada(root, sender, head, f"bloqueo-decisor:{tipo}",
                                 decisor, plano + marca_origen):
                continue
            enviar(root, "bloqueo", sender,
                   f"{texto} {_COPIA}: {decisor} · autoriza:{tipo}{marca_origen}",
                   pm=decisor, hecho=f"bloqueo-decisor:{tipo}",
                   objeto=sender, head=head)


def _plano_sin_origen(plano: str) -> str:
    """El plano sin la marca `(orig …)`: el MID del original cambia en cada
    envío y no debe romper la dedup de UN-MENSAJE-POR-HECHO."""
    import core.roles as roles
    return " ".join(roles._ORIGEN_COPIA_RE.sub("", plano).split())


def _copia_ya_enviada(root: str, objeto: str, head: str, hecho: str,
                       buzon: str, plano: str) -> bool:
    """¿Ya salió esta copia al decisor? Compara sin la marca de origen."""
    nuevo = _plano_sin_origen(plano)
    for fila in _leer_hechos(root):
        if (fila.get("clase") == hecho and fila.get("objeto") == objeto
                and fila.get("head") == head and fila.get("buzon") == buzon
                and any(_plano_sin_origen(t) == nuevo
                        for t in fila.get("textos", []))):
            return True
    return False


def reclasificar_entrada(root: str, to: str, sender: str, texto: str) -> str:
    """Un `[bloqueo]` de PM al PO sin pregunta se entrega como `[aviso]`.

    El mensaje NO se pierde y NO levanta ValueError: cambia de etiqueta y el
    remitente ve por stderr cómo pedir respuesta. `[bloqueo]` de dev a PM y los
    de sistema siguen como antes. Si el dev pide una autorización, `store.send`
    la copia al buzón que la decide (`autoriza:<tipo>`) con el MID del original
    ya asignado; el original sigue hacia su PM.
    """
    import messaging.to_owner as al_dueno
    import messaging.mailbox as inbox
    import core.roles as roles
    if os.path.abspath(inbox.path_of(root, to)) != os.path.abspath(
            inbox.path_of(root, roles.po(root))):
        return texto
    if (sender in (to, roles.po(root), roles.PO_POR_DEFECTO)
            or sender in inbox.SISTEMA or not roles.es_pm(sender, root)):
        return texto
    if not re.match(r"^\[bloqueo\]", texto or "", re.I):
        return texto
    if al_dueno.es_pregunta(texto):
        return texto
    print("bloqueo sin pregunta: enviado como [aviso]; "
          "termina con ¿…? si necesitas respuesta", file=sys.stderr)
    return re.sub(r"^\[bloqueo\]", "[aviso] reclasificado: sin pregunta",
                  texto or "", count=1, flags=re.I)


def _escribir_hechos(root: str, change) -> None:
    import messaging.mailbox as inbox

    def cambio(old: str):
        filas = []
        for linea in (old or "").splitlines():
            try:
                fila = json.loads(linea)
            except ValueError:
                continue
            if isinstance(fila, dict):
                filas.append(fila)
        nuevas = change(filas)
        return "".join(json.dumps(f, ensure_ascii=False) + "\n" for f in nuevas), None

    inbox._locked_update(os.path.join(root, _INDICE), cambio)


def reemplazar(root: str, anterior: dict, mid: str) -> None:
    """La fila sin leer del hecho anterior queda leída por el sistema y anotada.

    Público (WAKE-AGRUPADO R2): lo llaman otros módulos (skill_sync), no solo
    este. El nombre privado queda como alias de compatibilidad.
    """
    import messaging.mailbox as inbox
    sello = inbox.now()

    def cambio(old: str) -> tuple[str, int]:
        out, n = [], 0
        for linea in old.splitlines():
            fila = inbox.ROW.match(linea)
            if fila:
                celdas = [c.strip() for c in inbox.CELL.split(fila.group(2))]
                if len(celdas) == 4:
                    msg = inbox.Message(fila.group(1), *celdas)
                    if msg.id == anterior.get("mid") and msg.unread:
                        msg.read = sello
                        msg.text = f"{msg.text} (sistema: reemplazado por {mid})"
                        linea = msg.row()
                        n += 1
            out.append(linea)
        return "\n".join(out) + "\n", n

    try:
        ruta = inbox.path_of(root, anterior.get("buzon") or "")
    except ValueError:
        return
    if os.path.isfile(ruta):
        inbox._locked_update(ruta, cambio)


def _pedido(root: str, ticket: str | None, pr: int | None) -> dict:
    """El recibo del pedido: lo que dice el ticket o lo que registroó la PR."""
    from core.records import pedidos_de_pr, recibos  # CORTE-CAPAS-MAILBOX: capa 0
    if ticket:
        for pid, datos, _ruta in recibos(root):
            if pid == ticket or datos.get("ticket") == ticket:
                return datos
    if pr is not None:
        ids = set(pedidos_de_pr(root, pr))
        for pid, datos, _ruta in recibos(root):
            if pid in ids:
                return datos
    return {}


def _buzon_firma(root: str, pedido: dict, pr: int | None) -> list[str]:
    """Buzones de los roles que firman esta PR según la política vigente."""
    project = pedido.get("project")
    if not project:
        return []
    from worktree.approvals import _ui_de_pr, politica
    import core.roles as roles
    ui = _ui_de_pr(root, pr) if pr is not None else None
    firmantes = politica(project, ui=(ui is not False))
    return [b for rol in firmantes
            if (b := roles.buzon_de_rol(rol, root))]


def _destinos(root: str, clase: str, *, ticket: str | None,
              pr: int | None, pm: str | None) -> list[str]:
    """Buzones resolubles para la clase; `pm` es el destino explícito de la línea."""
    if pm:
        return [pm]
    rol = TABLA[clase][0]
    if rol == "al-dueno":
        import messaging.to_owner as al_dueno
        return [al_dueno.asistente(root)]
    if rol == "pm":
        return [b for b in [_pedido(root, ticket, pr).get("pm")] if b]
    pedido = _pedido(root, ticket, pr)
    if rol == "firma":
        return _buzon_firma(root, pedido, pr)
    import core.roles as roles
    return [b for b in [roles.buzon_de_rol(rol, root)] if b]


def _ventana(root: str) -> float:
    """UN-AVISO-POR-ESTADO: la ventana es un número de la config de relojes."""
    import core.thresholds as umbrales
    return float(umbrales.leer(root).get("aviso_ventana_s", 0))


def _juntar(root: str, buzon: str, mid: str, texto: str, clase: str,
            desperto: bool) -> None:
    """Suma un hecho al mensaje sin leer; no abre turno si el grupo ya despertó."""
    import messaging.mailbox as inbox
    nuevo = " ".join(texto.split()).replace("|", "\\|")

    def cambio(old: str):
        out = []
        for linea in old.splitlines():
            m = inbox.ROW.match(linea)
            if m:
                celdas = [c.strip() for c in inbox.CELL.split(m.group(2))]
                if len(celdas) == 4:
                    msg = inbox.Message(m.group(1), *celdas)
                    if msg.id == mid and msg.unread:
                        msg.text = f"{_MARCA.sub('', msg.text).rstrip()} · {nuevo} {{clase:{clase}}}"
                        linea = msg.row()
            out.append(linea)
        return "\n".join(out) + "\n", None

    inbox._locked_update(inbox.path_of(root, buzon), cambio)
    if not desperto and despierta_por_modo(clase):
        import core.projects as proyectos
        proyectos.suelto("despertar", root, buzon)


def hecho_merge(pr: int, head: str, desenlace: str) -> dict:
    """La única forma de armar la clave de un merge para `enviar`."""
    return {"hecho": "merge", "objeto": f"PR {pr}", "head": f"{head} · {desenlace}"}


def warn_broken_planner(root: str, cause: Exception | str) -> str | None:
    """Broken planner warns the PO once per error; the queue stays unchanged."""
    primera = (str(cause).strip().splitlines() or ["sin causa"])[0]
    clave = {"hecho": "lanzador", "objeto": "lanzables", "head": primera}
    if hecho_enviado(root, clave["hecho"], clave["objeto"], clave["head"]):
        return None
    try:
        return enviar(root, "bloqueo", "lanzador", f"[bloqueo] lanzador: sin lista de lanzables: {primera}", **clave)
    except Exception:
        return None


def marca_prefirma(resultado: dict) -> str | None:
    """M-92207: la ÚNICA marca que cabe en el buzón; detalles y avisos van al recibo.

    `marca_prefirma` es la única fuente de la longitud: `register.py` la suma al
    `margen` de `linea_aviso_pr` y aquí se anexa, sin tocar el tope de 300.
    """
    if not (resultado.get("detalles") or resultado.get("avisos")
            or resultado.get("devoluciones")):
        return None  # sin repo real no hay chequeo: no se añade un «ok» vacío
    n = len(resultado.get("avisos", []))
    return f"prefirma: ok, {n} avisos" if n else "prefirma: ok"


def texto_con_prefirma(texto: str, resultado: dict) -> str:
    """Anexa solo la marca compacta: nunca detalles ni texto de avisos (M-92207).

    Un solo renglón: el buzón es una tabla de una fila por mensaje y los saltos
    de línea romperían su lectura. El separador ` · ` mantiene legible el aviso.
    """
    marca = marca_prefirma(resultado)
    if not marca:
        return texto
    partes = [texto.strip()] if texto and texto.strip() else []
    partes.append(marca)
    return " · ".join(partes)


def devolucion_prefirma(root: str, entry: dict, data: dict, resultado: dict, *,
                        enviar_fn=None) -> str | None:
    """La PR vuelve al PM con el hallazgo literal; nunca avisa al PO.

    Mismo trato que un rojo del gate: `[bloqueo]`, clase `tecnico` y el buzón
    del PM del pedido. Sin hallazgos no envía nada.
    """
    if not resultado.get("devoluciones"):
        return None
    pr = data.get("pr")
    texto = (f"[bloqueo] prefirma: la PR #{pr} vuelve al PM; "
             + " · ".join(resultado["devoluciones"]))
    fn = enviar_fn or enviar
    pm = data.get("pm") or entry.get("pm")
    return fn(root, "tecnico", "registrar-pr", texto, ticket=entry.get("id"),
              pr=pr, pm=pm, objeto=data.get("objeto") or f"#{pr}",
              head=data.get("pr_head") or data.get("commit"))


def enviar(root: str, clase: str, remitente: str, texto: str, *,
           ticket: str | None = None, pr: int | None = None,
           pm: str | None = None, objeto: str | None = None,
           head: str | None = None, hecho: str | None = None) -> str | None:
    """Única entrada: resuelve destino, marca la clase y envía por `inbox.send`.

    Sin destinatario resoluble no descarta: va al asistente del dueño y el texto
    lo dice. Con `hecho`, el grupo del índice es (ticket, head, buzón): emisores
    distintos comparten un mensaje y un despertar dentro de la ventana de
    `umbrales`; un head nuevo reemplaza la fila sin leer anterior solo dentro de la misma clase de hecho. Un texto ya
    enviado al grupo no se reenvía nunca: la ventana decide solo si los textos
    distintos se juntan. Si la fila ya fue leída, el hecho nuevo envía un mensaje
    nuevo que abre su propio grupo. Sin `hecho`, la clave sigue siendo
    `(clase, objeto, head, buzon)` de siempre.
    """
    validar_clase(clase)
    if modo_de(clase) == "consultable":
        # RUST-32: state notices retired from the mailbox; consultable
        # classes keep only the JSONL constancy for the PO hook.
        import json as _json
        import os as _os
        base = _os.path.abspath(root)
        destino = _os.path.join(_os.path.dirname(base), ".sesiones", "estado-avisos.jsonl")
        try:
            _os.makedirs(_os.path.dirname(destino), exist_ok=True)
            with open(destino, "a", encoding="utf-8") as _f:
                _f.write(_json.dumps({"texto": texto, "ticket": ticket, "pr": pr}) + "\n")
        except OSError:
            pass
        return None
    destinos = _destinos(root, clase, ticket=ticket, pr=pr, pm=pm)
    sin_destino = not destinos
    if sin_destino:
        import messaging.to_owner as al_dueno
        destinos = [al_dueno.asistente(root)]
        texto = re.sub(r"^\[[^\]]+\]", "[al-dueño]", texto or "", count=1)
        if not texto.startswith("[al-dueño]"):
            texto = f"[al-dueño] {texto}"
        texto = f"{texto} (sin destinatario para {clase}; se envía por al-dueno)"
    destinos = list(dict.fromkeys(destinos))
    con_clave = objeto is not None and head is not None
    clave = hecho if hecho is not None else clase
    ahora = time.time() if con_clave else 0
    if con_clave:
        objeto, head = str(objeto), str(head)
        hechos = _leer_hechos(root)
        if hecho is None:
            enviados_ya = {(f.get("clase"), f.get("objeto"), f.get("head"), f.get("buzon"))
                           for f in hechos}
            restantes = [b for b in destinos if (clave, objeto, head, b) not in enviados_ya]
            if not restantes:
                return next((f.get("mid") for f in hechos
                             if (f.get("clase"), f.get("objeto"), f.get("head"))
                             == (clave, objeto, head) and f.get("buzon") in destinos), None)
            destinos = restantes
        else:
            import messaging.mailbox as inbox
            grupo = [f for f in hechos if f.get("objeto") == objeto
                     and f.get("head") == head and f.get("buzon") in destinos]
            plano = " ".join(texto.split())
            # UN-MENSAJE-POR-HECHO: un texto ya enviado al grupo nunca se reenvía.
            if any(plano in f.get("textos", []) for f in grupo):
                return next((f["mid"] for f in grupo if f.get("hecho")), None)
            # UN-AVISO-POR-ESTADO: solo se juntan las filas aún sin leer de la ventana.
            sin_leer = {b: {m.id for m in inbox.messages(root, b) if m.unread}
                        for b in destinos}
            frescas = {f["buzon"]: f for f in grupo
                       if f.get("hecho") and f.get("mid") in sin_leer.get(f.get("buzon"), ())
                       and ahora - f.get("ts", 0) <= _ventana(root)}
            for buzon, fila in frescas.items():
                _juntar(root, buzon, fila["mid"], texto, clase,
                        bool(fila.get("desperto")))
            if frescas:
                vivos = {f["mid"] for f in frescas.values()}
                def juntadas(filas: list[dict]) -> list[dict]:
                    for fila in filas:
                        if fila.get("mid") in vivos:
                            fila["ts"] = ahora
                            fila["textos"] = fila.get("textos", []) + [plano]
                            fila["desperto"] = (bool(fila.get("desperto"))
                                                or despierta_por_modo(clase))
                    return filas
                _escribir_hechos(root, juntadas)
            destinos = [b for b in destinos if b not in frescas]
            if not destinos:
                return next((f["mid"] for f in frescas.values()), None)
    marcado = f"{texto} {{clase:{clase}}}"
    import messaging.mailbox as inbox
    mid = None
    mids = {}
    for buzon in destinos:
        # El aviso de un ruteo sin destino lo firma el emisor de sistema canónico.
        de = "check" if sin_destino else remitente
        enviado = inbox.send(root, buzon, de, marcado)
        mids[buzon] = enviado
        mid = mid or enviado
    if con_clave and mid:
        def cambio(filas: list[dict]) -> list[dict]:
            viejas = [f for f in filas if f.get("objeto") == objeto
                      and f.get("buzon") in destinos and f.get("head") != head
                      and ((hecho is None and f.get("clase") == clave)
                           or (hecho is not None and f.get("clase") == clave))]
            for anterior in viejas:
                reemplazar(root, anterior, mids[anterior["buzon"]])
            nuevas = [{"clase": clave, "objeto": objeto, "head": head,
                       "mid": mids[buzon], "buzon": buzon} for buzon in destinos]
            if hecho is not None:
                for fila in nuevas:
                    fila.update(hecho=True, ts=ahora, textos=[plano],
                                desperto=despierta_por_modo(clase))
            return [f for f in filas if f not in viejas] + nuevas
        _escribir_hechos(root, cambio)
    return mid


def clase_de(texto: str) -> str | None:
    """La marca que `enviar` deja al final; la usa `inbox.send` si también la recibe."""
    return _llamar({"op": "ruteo.clase_de", "texto": texto}).get("clase")
