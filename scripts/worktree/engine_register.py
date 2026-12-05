"""MOTOR-AVANZAR, regla 2: entregado sin PR → abrir y registrar.

Con línea, solo cuando todos sus pedidos vivos están integrados: así el motor no
congela la línea con un pedido en vuelo. Sin línea (por pedido), apenas llega el
recibo `delivered`. `abrir_pr` empuja y crea (o reutiliza) la PR sobre la rama
correspondiente; el registro reutiliza el gate de entrega por árbol, sin suites
nuevas. Push, `gh` o `register_pr` que rechazan son `ValueError`: el motor los
convierte en una sola excepción con su `[encargo]`.
"""
from __future__ import annotations

import time

import worktree.pr_watch as pr_watch
import core.thresholds as umbrales

from core.records import epoch
from worktree import open_pr as abrir_pr; from gate import runner as _gate; from worktree import lines as lineas; from worktree import state as nucleo; from worktree import register as registro; from messaging import store as tienda
from worktree import batch as _lote

ORDEN = 20
MARCA_REGISTRO = "registro_quieta_ts"  # último re-registro: da una ventana al gate
MARCA_RECHAZO_GITHUB = "merge_github_rechazo"  # (pr, head) del último comentario rojo
MARCA_FIRMA_GITHUB = "merge_github_firma_pedida"  # (pr, head, url) del encargo de firma


def _comentario_merge(entry: dict, data: dict) -> dict | None:
    """MOTOR-MERGE-DESDE-GITHUB: «/merge» del dueño sobre una PR abierta.

    El único lector es `pr_watch.comentario_merge` (`gh pr view --json
    comments,commits`), sobre la cadencia de eventos del motor (sin cron
    nuevo). El comentario queda atado al head que vio el dueño: un push
    posterior lo invalida y hace falta otro `/merge`. Un `gh` con rate-limit
    alza `Espera` transitoria; cualquier otra duda es no (fail closed).
    """
    pr, F = data.get("pr"), data.get("pr_head")
    if (not isinstance(pr, int) or isinstance(pr, bool) or pr < 1
            or not isinstance(F, str) or not F):
        return None
    project = entry.get("project") or data.get("project")
    dueno = pr_watch.dueno_de(data)
    if not project or not dueno:
        return None
    try:
        comentario = pr_watch.comentario_merge(project, pr, dueno)
        if comentario is None:
            return None
        from worktree import merged_pr as pr_mergeada
        vista = pr_mergeada._vista_pr(project, pr)
        if vista.get("state") != "OPEN" or vista.get("mergeCommit"):
            return None
        return comentario
    except nucleo.Espera:
        raise  # rate-limit de `gh`: el motor lo guarda como espera transitoria
    except Exception:
        return None  # sin lectura concluyente no se mergea ni se comenta


def _firma_registrada(root: str, entry: dict, data: dict, comentario: dict) -> bool:
    """¿El escritor único ya firmó este `pr_head` citando la URL del `/merge`?

    Solo lectura del registro de firmas. El motor no escribe `aprobaciones.jsonl`
    a mano (M-2571): esa firma la produce el PO con `dev_worktree aprobar`, que
    exige identidad de sesión; sin esa fila no se mergea.
    """
    import json
    from pathlib import Path
    from core.config import raiz_gestion
    url = comentario.get("url")
    if not isinstance(url, str) or not url.startswith("https://"):
        return False
    pr, F = data["pr"], data["pr_head"]
    proyecto = entry.get("project") or data.get("project")
    gestion = data.get("gestion") or entry.get("gestion")
    ruta = Path(raiz_gestion(proyecto) if proyecto else gestion) / ".sesiones" / "aprobaciones.jsonl"
    try:
        filas = [json.loads(linea) for linea in ruta.read_text(encoding="utf-8").splitlines()]
    except (OSError, ValueError):
        return False
    return any(isinstance(f, dict) and f.get("pr") == pr and f.get("sha") == F
               and f.get("por") in ("po", "tecnica")
               and url in (f.get("nota") or "") for f in filas)


def _pedir_firma(root: str, entry: dict, data: dict, comentario: dict) -> None:
    """Encarga al PO la firma por el escritor existente, sobre el head de la PR.

    El motor no tiene identidad de sesión para firmar: `aprobaciones.aprobar`
    la exige y rechaza al que la invoca sin ella. El encargo trae el comando
    exacto, con `--sha` del head y una nota que cita la URL del comentario; una
    sola vez por (pr, head, url). M-2571: nada de escribir el registro a mano.
    """
    from core import turn
    import messaging.routing as ruteo
    pr, F, url = data["pr"], data["pr_head"], comentario["url"]
    marca = {"pr": pr, "head": F, "nota": url}
    if data.get(MARCA_FIRMA_GITHUB) == marca:
        return
    nota = f"comentario /merge del dueño en GitHub: {url}"
    project = entry.get("project") or data.get("project")
    cmd = turn.cita_para(project, 'dev_worktree', 'aprobar', str(root),
                         '--pr', str(pr), '--sha', F, '--nota', nota)
    ruteo.enviar(str(root), 'decision', 'motor',
                 f"[encargo] el dueño escribió /merge en la PR #{pr} sobre {F[:12]}: "
                 f"firma con el escritor existente — `{cmd}` — y el motor la mergea con gate.",
                 pr=pr, ticket=data.get("ticket"))
    tienda.proyectar_recibo(str(root), data["id"], None, **{MARCA_FIRMA_GITHUB: marca})


def _devolver_rojo(root: str, entry: dict, data: dict, exc: Exception) -> None:
    """Comenta en la PR el veredicto rojo y el log; una vez por (pr, head).

    El recibo queda sin marca de merge: `_mergear_desde_github` alza `Espera`
    de merge y la próxima pasada lo retoma cuando venza la ventana.
    """
    pr, F = data["pr"], data["pr_head"]
    detalle = str(exc).strip()
    motivo = (detalle.splitlines() or ["sin detalle"])[0][:400]
    marca = {"pr": pr, "head": F, "motivo": motivo}
    if data.get(MARCA_RECHAZO_GITHUB) == marca:
        return
    texto = (f"🔴 MOTOR-MERGE-DESDE-GITHUB: gate en rojo sobre la fusión F de "
             f"{F[:12]}; no se mergeó. Veredicto: {motivo}. "
             f"Log: {detalle[:1500]}. "
             "Corrige y escribe un /merge nuevo sobre el head para que el motor lo reintente.")
    try:
        pr_watch.comentar(entry.get("project") or data.get("project"), pr, texto)
    except nucleo.Espera:
        raise
    except Exception:
        return  # un `gh` que falla no deshace el rechazo; se reintenta
    tienda.proyectar_recibo(root, data["id"], None, **{MARCA_RECHAZO_GITHUB: marca})


def _mergear_desde_github(root: str, entry: dict, data: dict) -> None:
    """Entrega la candidata a `close.mergear` con `head=F`: gate y push de ese F."""
    from worktree import close as cierre
    pr, F = data["pr"], data["pr_head"]
    try:
        cierre.mergear(str(root), data["id"], pr, "", head=F, merge_auto=True)
    except nucleo.Espera:
        raise  # transitorio (rate-limit `gh`): sin comentario, retoma la pasada siguiente
    except Exception as exc:
        _devolver_rojo(root, entry, data, exc)
        raise nucleo.Espera(f"merge de GitHub en rojo: {exc}", tipo="merge", de=pr)


def _arbol_de_main(project: str, head: str) -> str | None:
    """Árbol que daría hoy la fusión de `head` con `origin/main`, si git lo dice."""
    from core import main as refmain
    try:
        main = nucleo.git(project, "rev-parse", refmain.REF)
        return registro.arbol_a_registrar(project, main, head)
    except Exception:
        return None


def _gate_vigente(entry: dict, data: dict, ahora: float) -> bool:
    """¿Veredicto de gate reciente sobre el `pr_head`, en el árbol de main actual?

    Único lector del libro (`dw.gate._filas_gate`). Sin fila no hay gate; una
    fila sin sello cuenta como vigente (fail-closed) y una vieja solo sigue
    vigente si su árbol es el que daría la fusión con el main de hoy.
    """
    head = data.get("pr_head")
    if not isinstance(head, str) or not head:
        return False
    tope = umbrales.leer(entry["project"]).get("gate_tope_s", 900)
    # El re-registro acaba de ocurrir: dale al gate su ventana antes de repetir.
    registro_ts = epoch(data.get(MARCA_REGISTRO))
    if registro_ts is not None and ahora - registro_ts <= tope:
        return True
    try:
        filas = _gate.filas_gate(entry["project"])
    except Exception:
        return True
    arbol = None
    for fila in reversed(filas):
        if fila.get("sha", fila.get("head")) != head or not fila.get("resultado"):
            continue
        sello = epoch(fila.get("fin_ts") or fila.get("fin") or fila.get("inicio"))
        if sello is None or ahora - sello <= tope:
            return True
        if arbol is None:
            arbol = _arbol_de_main(entry["project"], head)
        if arbol is not None and fila.get("tree") == arbol:
            return True
    return False


def _quieta(entry: dict, data: dict, ahora: float) -> bool:
    """PR por pedido entregada, sin dueño ni gate vigente: la retoma el motor."""
    return bool(not entry.get("linea") and data.get("status") == "delivered"
                and data.get("pr") and data.get("pr_head")
                and data.get("commit") != data["pr_head"]
                and not data.get("reubicada") and not data.get("reubicando")
                and not data.get("excepcion") and not data.get("espera")
                and not _gate_vigente(entry, data, ahora))


def _head_real(project: str, pr: int) -> str:
    """Head actual de la PR: el motor registra eso, nunca el commit del recibo."""
    return pr_watch.pull_identity(project, pr, require_open=True)["pr_head"]


def _pendientes(root: str, linea: str) -> list[str]:
    """Pedidos vivos de la línea que aún no están integrados."""
    return [pid for pid, data, _ in nucleo.recibos(root)
            if data.get("linea") == linea and data.get("status") not in nucleo.FINAL
            and not data.get("linea_integrada")]


def motivo_espera(root: str, entry: dict, data: dict) -> tuple[str, bool] | None:
    """Por qué no se registra hoy; el bool dice si necesita decisión del PM.

    Puente fino (RUST-62): la decisión vive en `relay request register-pr`;
    aquí solo se recoge lo que el binario no puede leer (línea, pendientes).
    """
    from core import rust_puente
    linea = entry.get("linea")
    pendientes = [pid for pid in _pendientes(root, linea) if pid != data["id"]] if linea else []
    try:
        ln = nucleo.line(root, linea) if linea else None
    except ValueError:
        ln = None
    existe = ln is not None or not linea
    salida = rust_puente.llamar("request register-pr", {"op": "motivo_espera",
        "estado": data.get("status"), "pr": data.get("pr"), "linea": linea,
        "pid": data.get("id"), "pendientes_sin_este": len(pendientes),
        "linea_pr": lineas._pr_de_linea(root, linea) if linea else None,
        "linea_corrige": bool(linea and lineas._corrige_devuelto(entry)),
        "linea_existe": existe, "linea_estado": (ln or {}).get("status"),
        "integrada": bool(data.get("linea_integrada"))})
    if salida.get("ninguno"):
        return None
    return salida["motivo"], bool(salida.get("pm"))


def aplica(root: str, entry: dict, data: dict) -> bool:
    if data.get("status") != "delivered":
        return False
    # MOTOR-MERGE-DESDE-GITHUB: antes de re-registrar, un `/merge` del dueño
    # atado al head manda la PR a `mergear` (gate sobre F, push de ese F).
    comentario = _comentario_merge(entry, data)
    if comentario is not None:
        data["_merge_comentario"] = comentario  # `avanzar` no repite la consulta a `gh`
        return True
    # RE-REGISTRA-REUBICADA: una PR ya registrada cuyo head cambió se registra
    # otra vez. `asegurar` la reencuentra por rama (push fast-forward: reubicar
    # fusiona, sin lease) y `register_pr` acepta el mismo número.
    if (not entry.get("linea") and data.get("pr") and data.get("pr_head")
            and data.get("reubicada") and data.get("commit") != data["pr_head"]
            and not data.get("reubicando")):
        return True
    # REGISTRA-PR-QUIETA: entregada con PR, sin excepción ni espera y sin gate
    # vigente sobre su head: el motor la retoma aunque nadie la haya reubicado.
    if _quieta(entry, data, time.time()):
        return True
    if data.get("pr"):
        return False
    # RETRY-PR-ABIERTA-REGISTRA: un recibo con rastro de PR propia se registra
    # solo aunque arrastre la línea y la espera del lote (#928). `pr_propia` es
    # el único detector, compartido con `decidir`; sin esto el retry queda
    # atrapado en una espera de lote que nadie resuelve. Solo acota al lote:
    # las líneas normales conservan su regla de pedidos sin integrar.
    if _lote.es_linea_lote(data.get("linea")) and _lote.pr_propia(data):
        return True
    if not entry.get("linea"):
        return True  # PR por pedido: no hay integración ni tope de línea que esperar
    if bool(data.get("linea_integrada")) and not _pendientes(root, entry["linea"]):
        return True
    motivo = motivo_espera(root, entry, data)
    if motivo:
        import worktree.engine as motor  # perezoso: motor importa la regla
        motor._espera(root, entry, data, "registrar", motivo[0], salida=motivo[1])
    return False


def _cerrar_superseded(root: str, entry: dict, data: dict, pr_nueva: int) -> None:
    """Cierra la PR de las entregas superseded por este pedido, si sigue abierta."""
    if entry.get("linea"):
        return
    ticket = abrir_pr.ticket_de(root, data["id"], data)
    if not ticket:
        return
    por_id = abrir_pr.tickets_por_id(root)
    fallos = []
    for pid, datos, _ruta in nucleo.recibos(root):
        if (datos.get("status") != "superseded"
                or datos.get("superseded_by") != data["id"]
                or abrir_pr.ticket_de(root, pid, datos, por_id) != ticket):
            continue
        anterior = datos.get("pr") or datos.get("pr_abierta")
        if not anterior or anterior == pr_nueva:
            continue
        project = datos.get("project") or entry["project"]
        if lineas._pr_sigue_abierta(project, anterior) is not True:
            continue
        try:
            pr_watch.gh(project, "pr", "close", str(anterior), "--comment",
                         f"Reemplazada por #{pr_nueva} ({data['id']})")
        except Exception as exc:  # un `gh` que falla no deshace el registro
            fallos.append(f"#{anterior}: {exc}")
    if fallos:
        tienda.proyectar_recibo(root, data["id"], None, cierre_pr_fallido=fallos)


def avanzar(root: str, entry: dict, data: dict) -> None:
    comentario = data.get("_merge_comentario") or _comentario_merge(entry, data)
    if comentario is not None:
        data["_merge_comentario"] = comentario
        if not _firma_registrada(root, entry, data, comentario):
            _pedir_firma(root, entry, data, comentario)
            raise nucleo.Espera(
                f"PR #{data['pr']}: /merge del dueño espera la firma del PO sobre "
                f"{data['pr_head'][:12]}", tipo="firma", de=data["pr"])
        _mergear_desde_github(root, entry, data)
        return
    linea = entry.get("linea")
    quieta = _quieta(entry, data, time.time())
    try:
        if quieta:
            # La PR ya existe: ni se empuja el commit viejo del recibo ni se
            # abre otra. `register_pr` acepta el mismo número sobre su head real.
            pr = data["pr"]
            sha = _head_real(entry["project"], pr)
        else:
            pr, sha = abrir_pr.asegurar(root, linea or data["id"])
        registro.register_pr(root, data["id"], pr, sha, via_linea=bool(linea))
        _cerrar_superseded(root, entry, data, pr)
        if quieta:  # rama quieta: no repetir sin gate
            tienda.proyectar_recibo(root, data["id"], None,
                                    **{MARCA_REGISTRO: time.time()})
    except nucleo.Espera:
        raise  # el motor la guarda como espera; el envoltorio no le borra el tipo
    except ValueError as exc:
        if linea:
            raise
        # Un atraso limpio NO se reubica: mergear integra la PR atrasada. Solo
        # el conflicto es excepción, y su [encargo] nombra la salida.
        from core import turn  # perezoso: sin importar el motor
        raise ValueError(
            f"{exc} Si main avanzó con conflicto, reubica el pedido {data['id']} "
            f"en su worktree con `{turn.cita('dev_worktree', 'reubicar', root, '--pedido', data['id'])}`; "
            "si la fusión es limpia, no reubiques. Tras reubicar, el motor empuja y "
            "re-registra solo: no corras registrar-pr") from exc
