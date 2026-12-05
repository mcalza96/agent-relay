#!/usr/bin/env python3
"""PR-MERGEADA-RANCIA: atajo de PR ya mergeada (chokepoint, sin tope).

Un recibo cuya PR ya está MERGED no se avisa como pendiente y se cierra sin
revisar firmas, rojo, preview ni candados (el merge ya ocurrió). Vive aquí y
no en `cierre.py`/`inbox.py` porque esos archivos están al tope de
`scripts/frontera.txt` (R5) y la deuda solo puede achicarse (M-155):
el glue en cada uno es de neto cero (una importación, una línea de llamada y
las líneas que reemplaza).

Puertos de parche de la suite: todo lo que consulta `gh` pasa por
`_vista_pr`; los dobles la parchan en este módulo (`dw.pr_mergeada`).
"""
from __future__ import annotations

from core import main as refmain
from core.records import deriva_returned, epoch, launch_records, recibos
import json
import os

import core.roles as roles


def _vista_pr(project: str, number: int) -> dict:
    """Una sola consulta `pr view`: estado, merge, head y nombre de la rama de la PR.

    Chokepoint de lectura del estado de una PR: la usa el cierre (`_merge_pr`),
    el atajo de PR ya mergeada (`mergear`) y el chequeo (`inbox`), sin una
    segunda consulta por PR y pasada.
    """
    import worktree.pr_watch as pr_watch  # import diferido: pr_watch importa inbox
    return json.loads(pr_watch.gh(project, "pr", "view", str(number),
                                   "--json", "state,mergeCommit,headRefOid,headRefName,headRepositoryOwner,title"))


def _veredicto_mergeada(vista, heads: set) -> bool:
    """Veredicto en el binario (RUST-63, puente): MERGED + head conocido + oid.

    Misma exigencia que el `if` que reemplaza; el `fetch` y el ancestro
    siguen aquí: son mecánica del llamador, no decisión (precedente
    `worktree/origin.py`: la sonda y el `git` no cruzan el puente).
    """
    from core import rust_puente
    respuesta = rust_puente.llamar("motor", {"op": "pr.mergeada", "vista": vista,
                                             "cabezas": sorted(heads)})
    return bool(respuesta.get("mergeada"))


def ya_mergeada(project: str, number: int, heads) -> str | None:
    """Oid del merge si la PR ya entró a main con un head conocido; si no, None.

    Única verificación de «PR mergeada»: MERGED, `headRefOid` entre los heads
    conocidos y el head ancestro de `origin/main`. Cualquier duda (sin red,
    proyecto ausente, sin heads, fetch caído) devuelve None (fail-closed).

    Usa los bindings de `cierre` (import diferido: `cierre` importa este módulo),
    los mismos que usaba el atajo cuando vivía allí: la suite los parcha ahí.
    """
    from worktree.close import _ancestor, git
    heads = {h for h in heads if isinstance(h, str) and h}
    if not heads:
        return None
    try:
        vista = _vista_pr(project, number)
        if not _veredicto_mergeada(vista, heads):
            return None
        git(project, "fetch", "origin", refmain.NOMBRE)
        main = git(project, "rev-parse", refmain.REF)
        if not _ancestor(project, vista["headRefOid"], main):
            return None
        return (vista.get("mergeCommit") or {}).get("oid") or None
    except Exception:
        return None


def _atajo_pr_mergeada(project: str, data: dict, number: int) -> str | None:
    """SHA de cierre si la PR ya está MERGED con el `pr_head` en origin/main.

    El merge ya ocurrió, así que no se revisa política de firmas, rojo ni
    candados: se pasa directo al cierre. Head movido o fuera de main (o
    cualquier duda) → None y el camino normal decide como si el atajo no
    existiera. La verificación es `ya_mergeada`.
    """
    return ya_mergeada(project, number, [data.get("pr_head")])


def constancia_pedido(root: str, pedido: dict) -> str | None:
    """Constancia si el pedido de merge de una PR ya mergeada es redundante.

    Heads conocidos: el del pedido o, sin él (CLI), los `pr_head` de los recibos
    de la PR en cualquier estado (el cerrado los conserva). Sin verificación
    completa devuelve None y el pedido sigue el camino de siempre.
    """
    pr = pedido.get("pr")
    heads = [pedido.get("head")]
    if not heads[0]:
        from worktree.state import recibos
        heads = [d.get("pr_head") for _, d, _ in recibos(root) if d.get("pr") == pr]
    oid = ya_mergeada(pedido["project"], pr, heads)
    return f"PR #{pr} ya mergeada ({oid[:12]})" if oid else None


def _esperados_cierre(project: str, data: dict, tip: str) -> set:
    """Commits que autorizan el cierre del worktree: el entregado y el `pr_head`.

    El recibo trae `pr_head` cuando se registró PR; el head puede haberse
    reubicado tras entregar, así que el worktree y la rama se comparan contra
    ambos (antes solo contra el commit entregado).

    Resuelve con el `_commit` de `cierre` (import diferido), el mismo que la
    suite parcha para `close`.
    """
    from worktree.close import _commit
    esperados = {tip}
    pr_head = data.get("pr_head")
    if isinstance(pr_head, str) and pr_head:
        esperados.add(_commit(project, pr_head))
    return esperados


def _puerta_mergear(project: str, data: dict, number: int, merge_auto: bool) -> str | None:
    """Entrada de `mergear --pr`: SHA si la PR ya está mergeada, si no None.

    Con el atajo se pasa directo al cierre (sin revisar preview, rojo ni
    candados). Sin atajo, preview solo se exige si la única regla de UI
    (`aprobaciones.ui_de_pr`) dice que esta PR tiene UI; el rojo se sigue
    exigiendo siempre, en el mismo orden. El llamador va a `_merge_pr`.
    """
    ya = _atajo_pr_mergeada(project, data, number)
    if ya is not None:
        return ya
    if not merge_auto and "preview" not in data:
        import core.records as registros
        from worktree import approvals as aprobaciones
        gestion = data.get("gestion")
        root = os.path.join(gestion, registros.INBOX) if gestion else ""
        if aprobaciones.ui_de_pr(root, number, datos=data) is not False:
            raise ValueError("registra el preview (dev_worktree.py preview) o --sin-preview antes del merge")
    from worktree.close import _exigir_rojo_registrado  # import diferido: cierre importa este módulo
    _exigir_rojo_registrado(data, number)
    return None


def _propuesta_mergeada(root: str, pid: str, datos: dict, ticket: str | None,
                        cache: dict) -> str | None:
    """Propone `mergear --pr` si la PR ya está MERGED, en vez del aviso de pendiente.

    Una sola consulta gh por PR durante la pasada (la misma que usa el cierre),
    cacheada en `cache`. Sin red o sin verificación, None (el aviso queda como
    antes); nunca inventa un merge.
    """
    project, pr = datos.get("project"), datos.get("pr")
    if (not isinstance(pr, int) or isinstance(pr, bool) or pr < 1
            or not isinstance(project, str) or not project):
        return None
    clave = (project, pr)
    if clave not in cache:
        try:
            vista = _vista_pr(project, pr)
        except Exception:
            vista = None
        cache[clave] = vista
    vista = cache[clave]
    if not isinstance(vista, dict) or vista.get("state") != "MERGED":
        return None
    return (f"mergeada: PR #{pr} ({ticket or pid}) ya está mergeada; no es pendiente. "
            f"Comando: python3 scripts/relay.py dev_worktree mergear {root} --pr {pr}")


def _estado_no_pendiente(root: str, pid: str, datos: dict, ticket: str | None) -> str | None:
    """Estado real de una entrega ya resuelta, o None si sigue pendiente.

    `deriva_returned` (capa 0, la misma que usa `review`) decide la devolución
    vigente sobre el commit entregado; la PR mergeada ya se descartó antes. El
    relanzamiento es un pedido del mismo ticket en `encolado`/`lanzado` creado
    después del recibo (recibos y log de la cola, una sola fuente cada uno).
    Sin fecha de entrega observable no se inventa relanzamiento (fail-closed).
    Nunca propone revisar ni mergear: el estado manda sobre el tiempo quieto.
    """
    ticket = ticket or datos.get("ticket")
    entregado = None
    if ticket:
        try:
            from worktree.state import receipt
            entregado = os.path.getmtime(receipt(root, pid))
        except (OSError, ValueError):
            pass
    pedidos: dict = {}
    if ticket:
        for entry in launch_records(root):
            if entry.get("ticket") == ticket and entry.get("id") != pid:
                pedidos[entry.get("id")] = dict(entry)
        for rid, rec, path in recibos(root):
            if rec.get("ticket") != ticket or rid == pid:
                continue
            pedidos.setdefault(rid, {}).update(
                {k: v for k, v in rec.items() if k != "id"})
            pedidos[rid]["_path"] = str(path)
    ronda = len(pedidos) + 1
    relanzado = False
    if entregado is not None:
        for entry in pedidos.values():
            if entry.get("status") not in ("encolado", "lanzado"):
                continue
            sello = epoch(entry.get("created")) or epoch(entry.get("ts"))
            if sello is None:
                try:
                    sello = os.path.getmtime(entry["_path"])
                except (KeyError, OSError):
                    continue
            if sello > entregado:
                relanzado = True
                break
    devuelta = deriva_returned(datos, False)
    if not (devuelta or relanzado):
        return None
    if devuelta and not relanzado:
        ronda += 1
    return f"devuelta, esperando R{ronda} ({ticket or pid}, PR #{datos['pr']})"


def _aviso_pr(root: str, pid: str, datos: dict, ticket: str | None, quieto: float,
              cache: dict) -> tuple:
    """Item (línea, etiqueta) de `_oportunidades` para un recibo con PR quieto.

    PR mergeada → propone el cierre; devuelta o relanzada → dice el estado real;
    si no, el aviso de espera de siempre con el mismo texto y etiqueta (el
    llamador hace un solo `items.append`).
    """
    propuesta = _propuesta_mergeada(root, pid, datos, ticket, cache)
    if propuesta is not None:
        return (propuesta, f"PR #{datos['pr']}")
    estado = _estado_no_pendiente(root, pid, datos, ticket)
    if estado is not None:
        return (estado, f"PR #{datos['pr']}")
    return ((f"espera: PR #{datos['pr']} ({ticket or pid}) registrado hace {quieto:.0f} min "
             f"sin merge. Accion: avisa a {roles.tecnica(root)} para que revise y mergee "
             f"(el PO no mergea)"), f"PR #{datos['pr']}")
