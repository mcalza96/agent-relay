"""Registro único de firmas que autorizan integrar un head exacto."""
from __future__ import annotations

from datetime import datetime, timezone
import contextlib
import io
import json
import os
from pathlib import Path
import re
import sys
import roles
import ruteo
import tomllib

_SHA = re.compile(r"^[0-9a-f]{40}$")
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

    La configuración la resuelve `roles.config` (`.agent-relay/proyecto.toml`
    manda, `.scrum.toml` es reserva). `ui` es un dato del PR, no un nombre de
    archivo. Sin dato se asume UI (fail closed: se exigen todas).
    """
    clave = "merge_autoriza" if ui else "merge_autoriza_sin_ui"
    config = roles.config(project)["datos"]
    firmas = config.get(clave, ["po"] if ui else ["tecnica"])
    validas = _firmas()
    if (not isinstance(firmas, list) or not firmas or
            any(not isinstance(f, str) or f not in validas for f in firmas) or
            len(set(firmas)) != len(firmas)):
        raise ValueError(f'configuración: {clave} debe ser una lista no vacía de roles de firma')
    return firmas


def _ui_de_pr(root: str, pr: int) -> bool | None:
    """¿Tiene UI este PR? None si no hay entrega registrada que lo diga.

    Solo `--sin-preview` (clave `preview` presente y vacía) declara un cambio
    sin UI. Un preview real (PID/puerto) y la clave `preview` AUSENTE son UI:
    el estado previo al registro del preview exige po y tecnica (fail closed).
    """
    from .nucleo import receipt
    from .registro import _pedidos_de_pr
    encontrado = False
    for pedido in _pedidos_de_pr(root, pr):
        ruta = receipt(root, pedido)
        if not ruta.is_file():
            continue
        try:
            datos = json.loads(ruta.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if datos.get("pr") != pr:
            continue
        encontrado = True
        if "preview" not in datos or datos["preview"]:
            return True
    return False if encontrado else None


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


def _cumple(project: str, root: str, pr: int, sha: str, ui: bool) -> bool:
    """¿Están todas las firmas exigidas? Sin efectos ni salida."""
    with contextlib.redirect_stdout(io.StringIO()):
        try:
            exigir(project, root, pr, sha, ui=ui)
        except ValueError:
            return False
    return True


def _texto_merge_fallido(pr: int, sha: str, error: BaseException,
                         linea: str | None = None) -> str:
    """Texto del bloqueo de merge, sin enviarlo: lo comparten las dos vías."""
    detalle = str(error).strip().splitlines()
    detalle = detalle[0] if detalle else "falló sin detalle"
    texto = (f"[bloqueo] falló el merge automático del PR #{pr} sobre {sha[:12]} "
             f"tras la última firma: {detalle}. La firma quedó registrada; "
             "el merge no se completó y requiere intervención.")
    return f"{texto} · {linea}" if linea else texto


def _aviso_merge_fallido(root: str, pr: int, sha: str, error: BaseException, *,
                         pedido: dict | None = None, gestion: str | None = None) -> str:
    """El merge rojo avisa al PM de la línea; candados/frontera piden autorización."""
    linea = None
    if pedido is not None:
        import gate_cola
        linea = gate_cola.linea_estado(gestion or root, pedido)
    texto = _texto_merge_fallido(pr, sha, error, linea=linea)
    datos = pedido or {}
    pm = datos.get("pm") or datos.get("quien")  # el PM de la línea, en recibo o en la cola
    ruteo.enviar(root, "tecnico", "mergear", texto, pr=pr,
                 pm=pm, ticket=datos.get("id"))
    if re.search(r"candados?|frontera", str(error), re.IGNORECASE):
        ruteo.enviar(root, "autorizacion", "mergear", texto, pr=pr,
                     ticket=datos.get("id"))
    return texto


def _aviso_falta_preview(root: str, pr: int, pedidos: list) -> str | None:
    """La firma está completa sin UI pero no hay preview registrado: avisa al rol.

    Sin dato de preview se sigue asumiendo UI (fail closed) y no se mergea;
    el aviso trae el comando exacto para registrar `--sin-preview`. Si algún
    recibo ya trae preview real, el `--sin-preview` sería falso y no se avisa.
    """
    from .nucleo import receipt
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
        comando = (f"python3 scripts/dev_worktree.py registrar-preview {root} "
                   f"--linea {linea} --sin-preview")
    else:
        comando = (f"python3 scripts/dev_worktree.py registrar-preview {root} "
                   f"--pedido {pedidos[0]} --sin-preview")
    texto = (f"[encargo] la firma de la PR #{pr} está completa sin UI pero no hay "
             f"preview registrado: sin preview se sigue asumiendo UI y no se mergea. "
             f"Si el cambio no tiene UI, el comando es: {comando}")
    clases = (("autorizacion", "estado") if roles.po(root) != roles.tecnica(root)
              else ("autorizacion",))
    for clase in clases:
        ruteo.enviar(root, clase, "aprobar", texto)
    return texto


def encolar_merge(entry: dict, *, root: str, candados_ok: str | None,
                  head: str, pr: int, linea: str | None = None,
                  request_id: str | None = None, merge_auto: bool = True,
                  sin_rojo: str | None = None) -> dict:
    """MERGE-EN-COLA: encola el merge y vuelve al tiro (`merge-encolado`).

    Misma forma que `gate_cola._encolar_regate`: origen línea o request_id,
    `head=sha`, `candados_ok` y `merge_auto=True`. El worker lo completa con
    `continuar_merge`, con turno; quien encola no corre ninguna suite.
    """
    import focus
    import gate_cola
    from .nucleo import _ruta_ticket
    pedido = gate_cola.encolar(
        entry["project"], sha=head, tipo="merge",
        ticket=entry.get("ticket"), pr=pr,
        clase=focus.clase_ticket(_ruta_ticket(entry)), quien=entry.get("pm"),
        etapa="merge", root=root, db_path="",
        candados_ok=candados_ok, merge_auto=merge_auto, sin_rojo=sin_rojo,
        head=head,
        origen={"linea": linea, "pr": pr} if linea is not None
        else {"request_id": request_id, "pr": pr})
    return {"estado": "merge-encolado", "gate_pedido": pedido["id"]}


def _mergear_encolado(root, request_id, pr, candados_ok, *, sin_rojo=None,
                      head=None, merge_auto=False) -> dict:
    """MERGE-EN-COLA punto 3: `mergear` de la CLI encola; el worker completa con turno.

    Vive aquí, no en el shim `dev_worktree.py`, para no exponer superficie nueva
    (candado CORTE-DW: ese módulo solo define `main`).
    """
    from . import cierre as _cierre
    if request_id is None:
        if pr is None:
            raise ValueError("indica --pedido o --pr")
        found = _cierre._pedidos_de_pr(root, pr)
        if not found:
            raise ValueError(f"PR #{pr} sin pedido: no hay retoque propio; crea el pedido con un PM")
        lineas = {_cierre._entry(root, i).get("linea") for i in found}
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
    import inbox
    from .nucleo import receipt
    from .registro import _pedidos_de_pr, head_de_pr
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
        return None
    candados_ok, datos = None, {}
    try:
        datos = json.loads(receipt(root, pedidos[0]).read_text(encoding="utf-8"))
        candados_ok = datos.get("candados_ok")
    except (OSError, ValueError):
        pass
    lanzamiento = lanzamientos.get(pedidos[0], {})
    entry = {**lanzamiento, "project": project,
             "gestion": lanzamiento.get("gestion") or str(Path(root).parent),
             "ticket": lanzamiento.get("ticket") or datos.get("ticket"),
             "pm": lanzamiento.get("pm")}
    linea = datos.get("linea")
    return encolar_merge(entry, root=root,
                         candados_ok=candados_ok, head=head, pr=pr,
                         linea=linea, request_id=None if linea else pedidos[0])


def _registrar_sin_preview(root: str, pr: int) -> None:
    """Registra el preview vacío de los pedidos del PR por el camino de registrar-preview.

    Corre antes de mirar la política: la firma que completa la política ya ve
    el preview registrado y no dispara el aviso de olvido. Un recibo con
    preview real se rechaza; nunca se pisa.
    """
    from .nucleo import receipt
    from .preview import register_preview
    from .registro import _pedidos_de_pr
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
    import inbox
    from gestion import raiz_gestion
    proyectos = {e["project"] for e in inbox.launch_records(root) if e.get("project")}
    if len(proyectos) != 1:
        raise ValueError(f"aprobar: el buzón no apunta a un único proyecto ({len(proyectos)})")
    project = proyectos.pop()
    ui = _ui_de_pr(root, pr) is not False
    requeridas = politica(project, ui=ui)
    por = next(rol for rol in _ROLES if rol in ocupados)
    if por not in requeridas:
        # Si el buzón ocupa también un rol exigido, firma por ese: una sola
        # firma del buzón basta (FIRMA-ROLES-UNIDOS). Con roles distintos no
        # hay alternativa y la conducta es la de siempre.
        alternativa = next((rol for rol in _ROLES
                            if rol in ocupados and rol in requeridas), None)
        if alternativa is None:
            raise ValueError(f"firma {por} no exigida por la política de este PR")
        por = alternativa
    if firma is not None:
        _rechazar_doble_firma(root, project, pr, sha, por, firma)
    if (candados_ok or "").strip():
        from .registro import _pedidos_de_pr
        for pedido in _pedidos_de_pr(root, pr):
            _registrar_candados_ok(root, pedido, candados_ok)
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
    # una herencia por patch-id anterior a esta firma. La guarda de entrega
    # `delivered` impide re-mergear una PR cerrada. El bloque vive en
    # `merge_si_cumple`, que también llama `registrar-pr` al completar.
    if _cumple(project, root, pr, sha, ui):
        merge_auto = merge_si_cumple(root, pr, sha)
        if merge_auto is not None:
            fila["merge_auto"] = merge_auto
    elif ui and not sin_preview and _cumple(project, root, pr, sha, False):
        # Firma completa sin UI pero con UI asumida (fail closed) no alcanza:
        # no se mergea y antes se salía en silencio. Avisa a los buzones
        # del rol con el comando exacto; la política no cambia.
        from .registro import _pedidos_de_pr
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


def _registrar_candados_ok(root: str, request_id: str, motivo: str | None) -> tuple | None:
    """Deja el motivo de --candados-ok en el recibo antes del merge (CANDADOS-GATE).

    Exige la misma sesión verificada que la firma y la guarda junto al
    motivo; sin motivo no hace nada.
    """
    motivo = (motivo or "").strip()
    if not motivo:
        return None
    firma = _sesion_firma(root)
    cambios = {"candados_ok": motivo}
    if firma is not None:
        cambios["candados_ok_firma"] = {"buzon": firma[0], "harness": firma[1],
                                        "sesion": firma[2]}
    from .transicion import transicionar
    transicionar(root, request_id, **cambios)
    return firma


def _sesion_de_buzon(root: str, buzon: str) -> tuple | None:
    """(harness, sesion) registrados para el buzón, o None (chokepoint PO-TECNICO).

    Lectura pura del registro único, sin concesiones ni efectos: solo dice
    qué sesión ocupa el buzón. Sin registro para el buzón no hay nada que
    fusionar.
    """
    import pm_sessions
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

    Con la sesión verificada, si ya firmó el otro rol, se rechaza: la firma
    del ocupante ya cubre ambos roles (ver `exigir`). Sin filas previas no
    hace nada.
    """
    from gestion import raiz_gestion
    ruta = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    validas = _firmas()
    if not ruta.is_file():
        return
    for linea in ruta.read_text(encoding="utf-8").splitlines():
        try:
            fila = json.loads(linea)
        except json.JSONDecodeError:
            continue
        if (fila.get("pr") == pr and fila.get("sha") == sha
                and fila.get("por") != por
                and fila.get("por") in validas
                and (fila.get("harness"), fila.get("sesion")) == tuple(firma)):
            raise ValueError(f"el rol ya firmó como {fila.get('por')}: una sola firma del rol "
                             f"por PR y SHA (nunca dos firmas del mismo actor)")


def _patch_id(project: str, sha: str) -> str | None:
    """`git diff <merge-base(origin/main, sha)> sha | git patch-id --stable`.

    None si no hay repo, no existe `origin/main` o el SHA no es consultable: en
    ese caso no hay equivalencia que reclamar y `exigir` sigue como siempre.
    """
    if not (Path(project) / ".git").exists() or not _SHA.fullmatch(sha):
        return None
    import subprocess
    from .nucleo import git
    try:
        base = git(project, "merge-base", "origin/main", sha)
        diff = git(project, "diff", base, sha)
    except (ValueError, OSError):
        return None
    if not diff:
        return None
    try:
        resultado = subprocess.run(["git", "patch-id", "--stable"], input=diff,
                                   capture_output=True, text=True)
    except OSError:
        return None
    if resultado.returncode or not resultado.stdout.strip():
        return None
    return resultado.stdout.split()[0]


def exigir(project: str, root: str, pr: int, sha: str, ui: bool | None = None) -> list[dict]:
    # MERGE-HEAD-DE-LA-PR: el juez solo admite el head que se va a mergear.
    # La herencia por patch-id se aplica sobre ese head (sincronización), nunca
    # sobre un sha distinto que un llamador quiera evaluar.
    from .registro import head_de_pr
    head = head_de_pr(root, pr)
    if head is not None and sha != head:
        raise ValueError(f"el sha {sha[:12]} no es el head registrado de la PR #{pr} "
                         f"({head[:12]}); las firmas y el merge van sobre el head exacto")
    # MOTOR-REVISAR: la revisión del PM es otra condición del mismo juez.
    # `faltantes` solo se llama aquí; un pedido sin `revisar ok` vigente
    # bloquea el merge aunque estén todas las firmas sobre el head.
    from .revision import faltantes
    sin_revision = faltantes(root, pr)
    if sin_revision:
        raise ValueError(f"falta la revisión del PM: {', '.join(sin_revision)}")
    if ui is None:
        ui = _ui_de_pr(root, pr) is not False
    requeridas = set(politica(project, ui=ui))
    from gestion import raiz_gestion
    ruta = Path(raiz_gestion(project)) / ".sesiones/aprobaciones.jsonl"
    filas = []
    if ruta.is_file():
        for linea in ruta.read_text(encoding="utf-8").splitlines():
            try:
                fila = json.loads(linea)
            except json.JSONDecodeError:
                continue
            if fila.get("pr") == pr and fila.get("por") in _ROLES:
                filas.append(fila)

    # Las filas de todos los roles se leen para resolver la identidad del
    # buzón; solo las exigidas cuentan como firmas directas sobre el head.
    exactas = {f["por"]: dict(f) for f in filas
               if f["por"] in requeridas and f.get("sha") == sha}
    usadas = list(exactas.values())
    heredadas = []
    pendientes_por_rol = sorted(requeridas - set(exactas))

    # Un delta idéntico contra el merge-base es la MISMA aprobación, aunque la
    # sincronización haya cambiado el head. Solo cubre el rol firmado (po no
    # cubre técnica ni al revés) y no escribe filas nuevas: se recalcula de git.
    if pendientes_por_rol:
        propio = _patch_id(project, sha)
        if propio is not None:
            for rol in pendientes_por_rol:
                for fila in filas:
                    origen = fila.get("sha")
                    if fila.get("por") != rol or origen == sha or not _SHA.fullmatch(origen or ""):
                        continue
                    if _patch_id(project, origen) == propio:
                        usada = dict(fila)
                        usada["heredada"] = f"heredada de {origen[:12]} (patch-id igual)"
                        usadas.append(usada)
                        heredadas.append(usada)
                        break

    pendientes = sorted(requeridas - {f["por"] for f in usadas})
    if pendientes:
        # FIRMA-ROLES-UNIDOS: la identidad es el buzón, los roles salen de él.
        # Una fila firmada por un buzón cubre todos los roles que ese buzón
        # ocupa hoy. Cuando po == técnica basta una firma; con roles distintos
        # el buzón de la fila no es el del rol pendiente y no cambia nada.
        for rol in list(pendientes):
            for f in list(usadas) + [f for f in filas if f.get("sha") == sha]:
                if rol not in _roles_de_buzon(root, _buzon_de_rol(root, f["por"])):
                    continue
                usada = dict(f)
                usada["cubre"] = f"cubre {rol} (mismo buzón)"
                usadas.append(usada)
                pendientes.remove(rol)
                break
    if pendientes:
        # PO-TECNICO: po y tecnica son la misma identidad (la ocupa una sola
        # sesión). Una firma verificada del ocupante cubre el rol pendiente:
        # si la sesión (harness, sesion) de una fila usada es la registrada
        # para el buzón del rol pendiente, ese rol queda cubierto sin
        # segunda firma. Sin registro o sin harness/sesion en la fila no hay
        # nada que fusionar (legado: comportamiento intacto).
        for rol in list(pendientes):
            buzon = roles.po(root) if rol == "po" else roles.tecnica(root)
            sesion = _sesion_de_buzon(root, buzon)
            if sesion is None:
                continue
            for f in usadas:
                if (f.get("harness"), f.get("sesion")) == sesion:
                    usada = dict(f)
                    usada["cubre"] = f"cubre {rol} (misma sesión del rol)"
                    usadas.append(usada)
                    pendientes.remove(rol)
                    break
    if pendientes:
        detalle = ""
        if heredadas:
            detalle = "; " + "; ".join(sorted({h["heredada"] for h in heredadas}))
        raise ValueError(f"faltan aprobaciones {', '.join(pendientes)} para PR #{pr} sobre HEAD {sha}; "
                         f"registra con: dev_worktree.py aprobar {root} --pr {pr} --sha {sha}{detalle}")
    if heredadas:
        print("; ".join(sorted({h["heredada"] for h in heredadas})))
    return usadas
