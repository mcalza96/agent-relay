#!/usr/bin/env python3
"""Registro de PR y helpers de preview previo al merge."""
from __future__ import annotations

from pathlib import Path
import fnmatch
import glob
import json
import os
import re
import sys
from .congela import _congelado
from .frontera_pr import _exigir_frontera, _frontera_en  # re-export: cierre.py lo importa de aquí
from .gate import _previa_fusion, _registrar_gate, _rojo_sin_fix, _traer_revision, _verdes, _via_sin_regate
from .lineas import _line_requests, sync_line
from .nucleo import DECISIONES, _ancestor, _commit, _entry, _integrated, _reporte, _ruta_ticket, _seccion, git, line, receipt


# TOPE-AL-MERGEAR (M-726 opción (i), M-1302/M-2): el commit que baja topes vive
# en la rama de la PR. Los dos guardias de abajo lo reconocen sin aflojar nada.
_TOPE_NUCLEO = "scripts/tope-nucleo.txt"
_AJUSTE_TOPE = "Ajusta tope-nucleo"


def _lineas_topes(texto: str) -> dict[str, int]:
    """`ruta:tope` de un blob de tope-nucleo.txt (comentarios y vacías fuera).

    Ante una entrada no reconocida levanta ValueError para que quien compara
    decida fail-closed: nunca se exime un diff que no se pudo leer.
    """
    topes = {}
    for linea in texto.splitlines():
        linea = linea.strip()
        if not linea or linea.startswith("#"):
            continue
        ruta, sep, valor = linea.rpartition(":")
        if not sep or not valor.strip().isdigit():
            raise ValueError(f"entrada no reconocida en tope-nucleo.txt: {linea!r}")
        topes[ruta] = int(valor)
    return topes


def _solo_achica_topes(antes: str, despues: str) -> bool:
    """True si `despues` solo baja topes y saca excepciones (tope <= 1.000).

    Nunca sube, nunca agrega entradas y nunca quita un tope que no cabe en
    1.000 (eso borraría el candado, no la excepción). Los comentarios no cuentan.
    """
    try:
        base, head = _lineas_topes(antes), _lineas_topes(despues)
    except ValueError:
        return False
    if any(ruta not in base or tope > base[ruta] for ruta, tope in head.items()):
        return False
    return all(ruta in head or tope <= 1000 for ruta, tope in base.items())


def _tope_nucleo_solo_achica(project: str, main: str, head: str) -> bool:
    """Compara los blobs `main`/`head` de tope-nucleo.txt; sin blob, fail-closed."""
    try:
        antes = git(project, "show", f"{main}:{_TOPE_NUCLEO}")
        despues = git(project, "show", f"{head}:{_TOPE_NUCLEO}")
    except (ValueError, OSError):
        return False
    return _solo_achica_topes(antes, despues)


def _toca_solo_tope_nucleo(project: str, sha: str) -> bool:
    """True si el commit `sha` toca únicamente tope-nucleo.txt; sin git, fail-closed."""
    try:
        tocados = [l.strip() for l in git(
            project, "diff-tree", "--no-commit-id", "--name-only", "-r", sha).splitlines()
            if l.strip()]
    except (ValueError, OSError):
        return False
    return bool(tocados) and set(tocados) == {_TOPE_NUCLEO}


def _tamanos_en_head(project: str, head: str) -> dict[str, int] | None:
    """Ruta -> líneas de los .py del núcleo en el árbol de `head`; None si falla.

    Lee blobs del head, no el checkout; `scripts/tests/` no cuenta (candados).
    """
    try:
        rutas = git(project, "ls-tree", "-r", "--name-only", head, "--", "scripts").splitlines()
        return {r: len(git(project, "show", f"{head}:{r}").splitlines())
                for r in (x.strip() for x in rutas)
                if r.endswith(".py") and not r.startswith("scripts/tests/")}
    except (ValueError, OSError):
        return None


def _ajuste_topes(antes: str, tamanos: dict[str, int]) -> tuple[str, list]:
    """Contenido nuevo del txt y cambios [(ruta, viejo, nuevo)]; puro.

    Baja cada tope al tamaño real (nunca sube) y saca la excepción si ya cabe
    en 1.000; lo demás se deja intacto: lo pone rojo el gate, no este ajuste.
    """
    cambios, salida = [], []
    for linea in antes.splitlines():
        texto = linea.strip()
        if not texto or texto.startswith("#"):
            salida.append(linea)
            continue
        ruta, sep, valor = texto.rpartition(":")
        if not sep or not valor.isdigit():
            salida.append(linea)
            continue
        viejo, n = int(valor), tamanos.get(ruta)
        if n is None:
            salida.append(linea)
            continue
        nuevo = min(viejo, n)
        if nuevo <= 1000:
            cambios.append((ruta, viejo, None))
        else:
            if nuevo < viejo:
                cambios.append((ruta, viejo, nuevo))
            salida.append(f"{ruta}:{nuevo}")
    return (("\n".join(salida) + "\n", cambios) if cambios else (antes, []))


def _subject_ajuste(cambios: list) -> str:
    """Subject del commit de ajuste: siempre arranca con `Ajusta tope-nucleo`."""
    bajas = [(r, v, n) for r, v, n in cambios if n is not None]
    sacadas = [r for r, _v, n in cambios if n is None]
    partes = []
    if bajas:
        partes.append(f"baja {Path(bajas[0][0]).name} {bajas[0][1]}->{bajas[0][2]}"
                      if len(bajas) == 1 else f"baja {len(bajas)} topes")
    if sacadas:
        partes.append(f"saca la excepción de {Path(sacadas[0]).name}"
                      if len(sacadas) == 1 else f"saca {len(sacadas)} excepciones")
    return f"{_AJUSTE_TOPE}: " + ", ".join(partes)


def _ajustar_topes_en_linea(root: str, entry: dict, observado: dict) -> dict:
    """Baja los topes del head de la PR y devuelve la identidad del nuevo head.

    `register_pr` lo llama antes de guardias/gate: se gatea ese head. Commit
    `Ajusta tope-nucleo…` con `--only` en el worktree de la línea + push. Sin
    cambios o sin txt devuelve `observado`; sin tamaños o worktree ajeno, falla cerrado.
    """
    import pr_watch
    if not entry.get("linea"):
        return observado
    ln = line(root, entry["linea"])
    project, directory, branch = ln["project"], ln["directory"], ln["branch"]
    head = observado["pr_head"]
    try:
        antes = git(project, "show", f"{head}:{_TOPE_NUCLEO}")
    except (ValueError, OSError):
        return observado  # repo sintético sin txt en el head: no hay commit
    try:
        tamanos = _tamanos_en_head(project, head)
        local = git(directory, "rev-parse", "HEAD")
        head_local = git(project, "rev-parse", head)
    except (ValueError, OSError):
        raise ValueError(f"registrar-pr no puede ajustar los topes de {_TOPE_NUCLEO}: "
                         "sin tamaños del tree o sin HEAD local; no se registra")
    if tamanos is None or local != head_local:
        raise ValueError(
            f"el worktree de la línea {entry['linea']} no está en el head del PR "
            f"{head[:12]}; ponlo en ese head antes de registrar-pr; no se registra")
    contenido, cambios = _ajuste_topes(antes, tamanos)
    if not cambios:
        return observado
    Path(directory, _TOPE_NUCLEO).write_text(contenido, encoding="utf-8")
    git(directory, "add", _TOPE_NUCLEO)
    git(directory, "commit", "--only", _TOPE_NUCLEO, "-m", _subject_ajuste(cambios))
    git(project, "push", "origin", branch)
    nuevo = pr_watch.pull_identity(project, observado["pr"])
    if nuevo["pr_head"] == head:
        raise ValueError(f"el ajuste no cambió el head del PR #{observado['pr']}; no se registra")
    try:
        subido = _lineas_topes(git(project, "show", f"{nuevo['pr_head']}:{_TOPE_NUCLEO}"))
    except (ValueError, OSError):
        subido = None
    if subido != _lineas_topes(contenido):
        raise ValueError(
            f"el head pusheado {nuevo['pr_head'][:12]} no trae el tope ajustado; no se registra")
    return nuevo


def _linea_atrasada_sin_conflicto(project: str | None, head: str | None) -> str | None:
    """Aviso «PR listo» para PR atrasada sin conflicto (PR-ATRASADA-AVISO), o None.

    Si atrasa y la fusión es limpia, quien firma no pide sincronizar: `aprobar`
    mergea con regate. Con head al día, conflicto o sin git, no hay línea.
    """
    if not project or not head:
        return None
    if not Path(project, ".git").exists():
        # Sin repo git no hay nada que comprobar (y los unitarios con
        # dobles nunca lanzan un proceso real): el aviso queda como antes.
        return None
    try:
        main = git(project, "rev-parse", "refs/remotes/origin/main")
        if _ancestor(project, main, head):
            return None
        limpia, _, _ = _previa_fusion(project, main, head)
    except (ValueError, OSError):
        return None
    if not limpia:
        return None
    return ("atrasada sin conflicto: firma; mergear la integra "
            "(regate incremental si hay solape). No pidas sincronizar.")


def _decisiones_entrega(reporte: Path | None, shas: tuple = ()) -> tuple[str | None, bool]:
    """Decisiones de la ronda del head registrado, e identificadas (AVISOS-VIEJOS).

    Marca SHA (completo/prefijo) o, sin marca, la primera ronda. Sin reporte,
    (None, True); si la ronda del head no cita decisiones ajenas, no se citan.
    """
    if reporte is None or not reporte.is_file():
        return None, True
    try:
        texto = reporte.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None, True
    decs = list(re.finditer(
        rf"(?m)^#{{2,4}}\s*{re.escape(DECISIONES)}\s*\n(.*?)(?=^#{{1,4}}\s|\Z)",
        texto, re.M | re.S))

    def contenido(m) -> str | None:
        decisiones = " ".join(m.group(1).split())[:600]
        if re.fullmatch(r"(?i)ningun[ao]\.?", decisiones or ""):
            return None
        return decisiones or None

    if not decs:
        return None, True
    marcas = set()
    for sha in shas:
        if isinstance(sha, str) and len(sha) >= 7:
            marcas.update((sha, sha[:12], sha[:7]))
    if marcas and any(m in texto for m in marcas):
        cortes = [0] + [m.start() for m in re.finditer(r"(?m)^##\s+", texto)] + [len(texto)]
        pos = min(texto.index(m) for m in marcas if m in texto)
        i = max(j for j, c in enumerate(cortes) if c <= pos)
        bloque = (cortes[i], cortes[i + 1])
        dentro = [m for m in decs if bloque[0] <= m.start() < bloque[1]]
        # La marca en el preámbulo (antes del primer `## `) no identifica
        # ronda: cae a la primera del reporte.
        if i > 0:
            if dentro:
                return contenido(dentro[0]), True
            return None, False
    return contenido(decs[0]), True


_TOPE_AVISO_PR = 300  # AVISOS-CORTOS: una línea, con la URL incluida


def _gate_resumen(project: str, pr: int, head: str) -> str:
    """`gate <resultado> <corridos>/<fallidos>/<errores>` de la fila del head.

    Sin fila legible, `gate sin fila`: el aviso nunca inventa un resultado.
    """
    import gestion
    ruta = Path(gestion.raiz_gestion(project), ".sesiones", "gates.jsonl")
    try:
        filas = [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines() if l.strip()]
    except (OSError, ValueError):
        return "gate sin fila"
    nombre = os.path.basename(os.path.abspath(project))
    fila = next((f for f in reversed(filas)
                 if f.get("proyecto") == nombre and f.get("pr") == pr
                 and f.get("sha", f.get("head")) == head and isinstance(f.get("tests"), dict)), None)
    if fila is None:
        return "gate sin fila"
    t = fila["tests"]
    return (f"gate {fila.get('resultado') or '?'} "
            f"{t.get('corridos', 0)}/{t.get('fallidos', 0)}/{t.get('errores', 0)}")


def _aviso_pr_texto(entry: dict, data: dict, *, firmas: list[str], reporte: Path | None,
                    decisiones: str | None, atrasada: str | None, token: str, alcance: str,
                    mirar: str | None = None, root: str | None = None) -> str:
    """Una línea con PR, head, ticket, PM, gate, firmas y ruta del reporte."""
    url = f"https://github.com/{data['pr_repo']}/pull/{data['pr']}"
    head = data["pr_head"][:12]
    ticket = entry.get("ticket") or entry["id"].split("--")[0]
    partes = [f"PR #{data['pr']}", head, ticket,
              f"PM {entry.get('pm') or '?'}",
              _gate_resumen(entry.get("project") or "", data["pr"], data["pr_head"]),
              f"firma {'+'.join(firmas)}", alcance,
              f"ver reporte {reporte or '?'}", url]
    if decisiones:
        partes.append(f"{'Decisiones fuera del ticket' if mirar else 'decisiones'}: {decisiones}")
    if atrasada:
        partes.append(atrasada)
    # Compatibilidad con el candado heredado de reportes que traen «Qué mirar
    # con sesión»: ese aviso conserva las tres citas que exige y no se acorta.
    legado = bool(mirar)
    if legado:
        partes.insert(0, "PR listo para revisión:")
        partes.append(f"Qué mirar con sesión: {mirar}")
        if root is not None:
            partes.append(f"Preview: python3 {Path(__file__).resolve()} preview {root} --pr {data['pr']}")
    partes.append(token)
    texto = "[encargo] " + " ".join(partes)
    if legado:
        return texto
    # AVISOS-CORTOS: el detalle está en el reporte; la línea nunca pasa de 300.
    if len(texto) > _TOPE_AVISO_PR and alcance:
        texto = texto.replace(f" {alcance}", "", 1)
    if len(texto) > _TOPE_AVISO_PR and reporte is not None:
        texto = texto.replace(str(reporte), reporte.name, 1)
    if len(texto) > _TOPE_AVISO_PR and decisiones:
        texto = texto.replace(f" decisiones: {decisiones}", "", 1)
    if len(texto) > _TOPE_AVISO_PR:
        texto = texto.replace(head, head[:7], 1)
    if len(texto) > _TOPE_AVISO_PR:
        # Último recurso: conserva PR/head/ticket al inicio y URL+token al final.
        cola = f"{url} {token}"
        texto = texto[:max(0, _TOPE_AVISO_PR - len(cola) - 1)].rstrip() + " " + cola
    return texto[:_TOPE_AVISO_PR]


def _avisar_pr_al_po(root: str, entry: dict, data: dict) -> str | None:
    """El aviso «PR listo» lo emite registrar-pr a quien firma, no el PM a mano (dueño, 2026-11-13).

    TECNICA-DIRECTA (dueño, 2026-11-23): el `[encargo]` va a los buzones de
    `politica(project, ui=_ui_de_pr(root, pr))` vía los buzones del rol
    (`roles`). Sin UI (registro
    con `--sin-preview`) va a `tecnica`; con UI a `po` y `tecnica`; sin dato de
    UI (None) fail-closed a todas las firmas de `merge_autoriza`. AVISOS-CORTOS:
    un solo mensaje por buzón aunque dos firmas lo ocupen, y ese mensaje nombra
    a todas las firmas pedidas. Sin UI el PO recibe un aviso informativo solo si
    su buzón no recibió ya el encargo. Ningún buzón literal en el código.

    Usa el mismo token que pr_watch, que así lo reconoce como entregado y no lo duplica.
    El aviso al PO sin UI lleva el mismo token para que el barrido lo dé por
    entregado. Idempotente: un segundo registrar-pr del mismo head no vuelve a avisar.
    """
    import inbox
    import pr_watch
    from .aprobaciones import _ui_de_pr, politica
    import roles
    token = f"[pr:{data['pr_repo']}#{data['pr']}@{data['pr_head']}]"
    if pr_watch._already_delivered(Path(root), token):
        return None
    reporte = _reporte(entry)
    mirar = _seccion(reporte, "Qué mirar con sesión")
    decisiones, _identificada = _decisiones_entrega(
        reporte, (data.get("commit"), data.get("pr_head")))
    if decisiones and re.fullmatch(r"(?i)ningun[ao]\.?", decisiones):
        decisiones = None
    if entry.get("linea"):
        # T-CONGELA (E4: anuncio parcial con 4 tickets en la línea): el aviso
        # lista TODOS los pedidos de la línea, no solo el que registra.
        pedidos = sorted(d["id"] for d in _line_requests(root, entry["linea"]) if d.get("id"))
        alcance = f"(pedidos {', '.join(pedidos)})" if pedidos else f"(pedido {entry['id']},)"
    else:
        alcance = f"(pedido {entry['id']},)"
    aviso_atrasada = _linea_atrasada_sin_conflicto(entry.get("project"), data.get("pr_head"))
    ui = _ui_de_pr(root, data["pr"])
    firmas = politica(entry["project"], ui=(ui is not False))
    buzones = {"po": roles.po(root), "tecnica": roles.tecnica(root)}
    por_buzon: dict[str, list[str]] = {}
    for firma in firmas:
        por_buzon.setdefault(buzones[firma], []).append(firma)
    mid = None
    for buzon, pedidas in por_buzon.items():
        texto = _aviso_pr_texto(entry, data, firmas=pedidas, reporte=reporte,
                                decisiones=decisiones, atrasada=aviso_atrasada,
                                token=token, alcance=alcance, mirar=mirar, root=root)
        enviado = inbox.send(root, buzon, "registrar-pr", texto)
        if mid is None:
            mid = enviado
    if ui is False:
        # Sin UI el PO no firma ni revisa preview: solo constancia. Etiqueta
        # [aviso] (informativa, no un encargo): [estado] no existe en
        # inbox.ETIQUETAS y send la rechazaría. Si PO y técnica comparten buzón,
        # ese buzón ya recibió el encargo y no recibe una segunda línea.
        buzon_po = roles.po(root)
        if buzon_po not in por_buzon:
            inbox.send(root, buzon_po, "registrar-pr",
                       f"[aviso] PR #{data['pr']} registrado sin UI {alcance} "
                       f"head {data['pr_head'][:12]}): sin preview, el encargo fue a la "
                       f"firma tecnica; sin acción requerida. {token}")
    return mid


def _mover_fila_reported(gestion: str | None, ticket: str | None) -> str | None:
    """Mueve la fila del ticket a `reported` al registrar el PR (TABLERO-EN-CODIGO).

    Sin ticket o sin `epic-*/STATUS.md` no hay fila; si ya está en reported no
    hace nada (re-registro idempotente, como `_cerrar_fila_tablero` con closed).
    """
    import cierre_auto
    import status
    if not gestion or not ticket:
        return None
    if not glob.glob(os.path.join(gestion, "epic-*", "STATUS.md")):
        return None
    filas = cierre_auto._filas(gestion, ticket)
    if len(filas) == 1 and status.estado_de(filas[0][2][3]) == "reported":
        return None
    return status.marcar(gestion, ticket, "reported")


def _pr_viejo_cerrado_sin_mergear(entry: dict, viejo: int, repo: str) -> bool:
    """El PR viejo está CLOSED y sin mergear en GitHub (vía `pr_watch._gh`).

    `pull_identity` descarta el estado, así que se lee `pulls/{n}` directo;
    la pertenencia al repo de origin ya la validó `pull_identity`.
    """
    import pr_watch
    raw = json.loads(pr_watch._gh(entry["project"], "api", f"repos/{repo}/pulls/{viejo}"))
    if not isinstance(raw, dict):
        raise ValueError("respuesta de PR inválida")
    return (raw.get("state") == "closed" and raw.get("merged") is not True
            and not raw.get("merged_at"))


def _pr_registration(entry: dict, data: dict, pr: int, sha: str | None = None,
                     branch: str | None = None, *, require_open: bool = False) -> dict:
    import pr_watch
    if any(data.get(key) != entry.get(key) for key in
           ("id", "project", "branch", "base", "gestion", "directory", "session")):
        raise ValueError("la entrega no corresponde al lanzamiento")
    if data.get("status") != "delivered":
        raise ValueError("solo una entrega pendiente admite registrar PR o preview")
    reemplazo = None
    if "pr" in data and data["pr"] != pr:
        viejo = data["pr"]
        repo_viejo = pr_watch.pull_identity(entry["project"], viejo)["pr_repo"]
        if not _pr_viejo_cerrado_sin_mergear(entry, viejo, repo_viejo):
            raise ValueError(f"cierra el PR #{viejo} primero; "
                             "ya existe un PR distinto registrado y no se sobrescribe")
        reemplazo = viejo
    observed = (pr_watch.pull_identity(entry["project"], pr, require_open=True)
                if require_open else pr_watch.pull_identity(entry["project"], pr))
    if reemplazo is not None:
        observed["pr_reemplazado"] = reemplazo
    if data.get("pr_repo", observed["pr_repo"]).lower() != observed["pr_repo"].lower():
        raise ValueError("ya existe otro repositorio registrado; no se sobrescribe")
    git(entry["project"], "check-ref-format", "--branch", observed["pr_branch"])
    if branch is not None and branch != observed["pr_branch"]:
        raise ValueError("la rama indicada no corresponde al PR real")
    if sha is not None and _commit(entry["project"], sha) != observed["pr_head"]:
        raise ValueError("el SHA revisado no corresponde al head real del PR")
    if data.get("reubicando"):
        raise ValueError("reubicación en curso; termina con reubicar --continuar o --abortar")
    if require_open:
        # El PM verificó la entrega al registrar este HEAD. Aquí se comprueba su vigencia.
        if data.get("pr_head") != observed["pr_head"]:
            raise ValueError("el head del PR cambió o falta; el PM debe registrar-pr tras revisarlo")
        return observed
    pr_head = _commit(entry["project"], observed["pr_head"])
    try:
        _integrated(entry, pr_head, data["commit"])
    except ValueError as exc:
        if entry.get("linea"):
            raise ValueError(
                f"el head del PR no contiene la entrega {entry['id']}; intégrala a la línea "
                f"{entry['linea']} con `dev_worktree.py integrar` y registra el PR por línea con "
                f"`dev_worktree.py registrar-pr --linea {entry['linea']}`") from exc
        raise ValueError("el head del PR no contiene la entrega; reubícala con dev_worktree.py reubicar "
                         "y abre el PR desde la rama del pedido") from exc
    return observed


def _exigir_linea_solo_codigo(root: str, name: str) -> None:
    """LINEA-SOLO-CODIGO: la línea solo trae integrar/sincronizar/revertir.

    Solo mira `--first-parent` (los commits de main entran por el 2º padre;
    `Reintegra` cuenta como integrar). TOPE-AL-MERGEAR (M-2): admite además
    `Ajusta tope-nucleo` solo si el commit toca únicamente el txt.
    """
    ln = line(root, name)
    project = ln["project"]
    head = git(project, "rev-parse", f"refs/heads/{ln['branch']}")
    base = ln["base"]
    if head == base:
        return
    if not _ancestor(project, base, head):
        raise ValueError(
            f"la línea {name} no desciende de su base {base[:12]}: ábrela de nuevo e integra "
            f"solo con `dev_worktree.py integrar` y `dev_worktree.py linea sincronizar`, y repite "
            f"`dev_worktree.py registrar-pr --linea {name} --pr <n> --sha <nuevo-head>`")
    remedio = (f"Descarta la línea con `dev_worktree.py linea descartar {root} "
               f"--linea {name} --motivo \"<motivo>\"`, vuelve a abrirla e integra solo con "
               f"`dev_worktree.py integrar` y "
               f"`dev_worktree.py linea sincronizar`, y repite "
               f"`dev_worktree.py registrar-pr --linea {name} --pr <n> --sha <nuevo-head>`")
    for row in git(project, "log", "--first-parent", "--format=%H %s", f"{base}..{head}").splitlines():
        sha, _, subject = row.partition(" ")
        if subject.startswith(("Integra ", "Reintegra ", "Sincroniza ", "Revierte integra ")):
            continue
        if subject.startswith(_AJUSTE_TOPE):
            if _toca_solo_tope_nucleo(project, sha):
                continue
            raise ValueError(
                f"la línea {name} trae el commit de ajuste {sha[:12]} («{subject}») que toca "
                f"archivos además de {_TOPE_NUCLEO}: el ajuste del tope no puede mezclarse con "
                f"código. {remedio}")
        raise ValueError(
            f"la línea {name} trae un commit directo {sha[:12]} («{subject}»): solo se admite "
            f"`Integra ... en {ln['branch']}`, `Sincroniza {ln['branch']} con main ...` o "
            f"`Revierte integra ...`. {remedio}")


def _autosincronizar(root: str, entry: dict, pr: int, observado: dict) -> dict:
    """Punto 7.1: head atrás sin conflicto → `sync_line` + push; devuelve el head re-observado.

    `--no-ff` en el worktree de la línea (nunca reescribe SHA integrados).
    Solo líneas: el pedido suelto no tiene worktree del PM para fusionar.
    """
    import pr_watch
    res = sync_line(root, entry["linea"])
    git(entry["project"], "push", "origin", line(root, entry["linea"])["branch"])
    nuevo = pr_watch.pull_identity(entry["project"], pr)
    if nuevo["pr_head"] != res["head"]:
        raise ValueError(f"el head del PR #{pr} cambió tras sincronizar (local {res['head'][:12]}, "
                         f"remoto {nuevo['pr_head'][:12]}); revisa y repite registrar-pr; no se registra")
    return nuevo


def _solapado_con_otro_pr(root: str, entry: dict, project: str, pr: int, head: str, main: str) -> tuple | None:
    """(otro_pr, [archivos]) si otro PR abierto toca los mismos archivos, o None (punto 7.2).

    Evita gates perdidos en paralelo; un `gh` por candidato + diffs por
    merge-base, sin suites. La propia línea y lo cerrado no bloquean.
    """
    import pr_watch
    try:
        base_propia = git(project, "merge-base", main, head)
    except ValueError:
        return None
    propios = {l for l in git(project, "diff", "--name-only", "--no-renames",
                               base_propia, head).splitlines() if l.strip()}
    if not propios:
        return None
    for path in sorted((Path(root) / ".lanzar").glob("*.delivery")):
        try:
            data = json.loads(path.read_text())
        except (OSError, ValueError):
            continue
        otro = data.get("pr")
        if not isinstance(otro, int) or isinstance(otro, bool) or otro == pr:
            continue
        if data.get("status") != "delivered":
            continue
        if data.get("linea") is not None and data.get("linea") == entry.get("linea"):
            continue
        try:
            identidad = pr_watch.pull_identity(project, otro, require_open=True)
            _traer_revision(project, otro, identidad["pr_head"])
            base_otra = git(project, "merge-base", main, identidad["pr_head"])
        except ValueError:
            continue
        solape = sorted(propios & {l for l in git(
            project, "diff", "--name-only", "--no-renames",
            base_otra, identidad["pr_head"]).splitlines() if l.strip()})
        if solape:
            return otro, solape


def _rechazo_congela(entry: dict, project: str, main: str, head: str) -> str | None:
    """Congelamiento declarado que el diff `main...head` rompería, o None (CONGELA-EN-CODIGO).

    Misma semántica que `congela._congelado` en `lanzar`; exentos el dueño y
    quien libera. Sin gestión o ticket no hay nada que congelar.
    """
    g = entry.get("gestion") or ""
    t = entry.get("ticket") or ""
    if not g or not t:
        return None
    try:
        # Tres puntos: el diff es contra el merge-base, no contra la punta de
        # main. Así lo que main avanzó después de que la PR bifurcara no se
        # cuenta como revertido por la PR (falso congelamiento).
        archivos = {l for l in git(project, "diff", "--name-only", "--no-renames",
                                   f"{main}...{head}").splitlines() if l.strip()}
    except ValueError:
        return None
    return _congelado(g, archivos, t)


def _exigir_adapters_en_files(entry: dict, project: str, base: str, head: str,
                               *, root: str | None = None) -> bool:
    # Tres puntos: diff contra el merge-base. Con dos puntos, un main que
    # avanzó tocando scripts/harness.py lo muestra como revertido por la PR
    # y la rechaza en falso «sin adapters/*/harness.py en Files» (M-2596).
    cambios = git(project, "diff", "--name-only", f"{base}...{head}").splitlines()
    toca_puerto = "scripts/harness.py" in cambios
    toca_adapter = any(re.fullmatch(r"adapters/[^/]+/harness\.py", ruta) for ruta in cambios)
    if not toca_puerto and not toca_adapter:
        return False
    if not toca_puerto:
        return True
    from lanzables import _archivos_ticket

    def _declara(e: dict) -> bool:
        _, archivos = _archivos_ticket(e.get("gestion") or "",
                                       e.get("ticket") or e["id"].split("--")[0])
        return "adapters/*/harness.py" in archivos

    linea = entry.get("linea")
    if linea and root is not None:
        # LINEA-FILES-PUERTO: en una PR de línea el diff es de toda la línea,
        # pero la exigencia se evalúa por aporte: solo el ticket cuyo aporte
        # toca scripts/harness.py necesita declararlo. El aporte es el diff
        # base...commit de su entrega (igual que `_cambiados` en entrega).
        tocadores = 0
        for d in _line_requests(root, linea):
            pid = d.get("id")
            commit = d.get("commit")
            if not pid or not commit:
                continue
            try:
                e = _entry(root, pid)
            except ValueError:
                continue
            try:
                aporte = git(project, "diff", "--name-only",
                             e["base"], commit).splitlines()
            except ValueError:
                continue
            if "scripts/harness.py" not in aporte:
                continue
            tocadores += 1
            if _ruta_ticket(e) is None:
                raise ValueError("ticket que modifica scripts/harness.py no tiene archivo de ticket")
            if not _declara(e):
                raise ValueError("registrar-pr rechaza ticket que toca el puerto sin adapters/*/harness.py en Files")
        if tocadores:
            return True
        # Sin aporte que lo toque (commit directo en la línea o sin recibo):
        # fail-closed sobre el pedido que registra, como el pedido suelto.
    ticket = _ruta_ticket(entry)
    if ticket is None:
        raise ValueError("ticket que modifica scripts/harness.py no tiene archivo de ticket")
    # FILES-EN-DIFF: la única lista de `## Files` es `_archivos_ticket` (el
    # mismo lector que usa lanzables para el choque). Antes este gate re-parseaba
    # la sección por su cuenta; se borra ese parseo para no tener dos fuentes.
    if not _declara(entry):
        raise ValueError("registrar-pr rechaza ticket que toca el puerto sin adapters/*/harness.py en Files")
    return True


# FILES-EN-DIFF (dueño M-3121): formato de cita de una ampliación de `## Files`.
# PR #231 (2e95e99) ya trajo `_EXCEPCION_RE` a main: se importa directo, sin el
# try/except ni el patrón duplicado del R2 (M-3194).
from .entrega import _EXCEPCION_RE
from .files_derivados import derivados as _derivados_de_files
_M_NNN_RE = re.compile(r"\bM-\d+\b", re.IGNORECASE)
_SECCION_FILES_RE = re.compile(r"^##\s+Files\b", re.IGNORECASE)


def _lineas_files(ruta: Path) -> list[str] | None:
    """Líneas de la sección `## Files` (sin el encabezado), o None si no existe."""
    dentro, lineas = False, []
    for linea in ruta.read_text(encoding="utf-8").splitlines():
        if _SECCION_FILES_RE.match(linea):
            dentro = True
            continue
        if dentro and re.match(r"^##\s+", linea):
            break
        if dentro:
            lineas.append(linea)
    return lineas if dentro else None


def _decision_en_buzon(root: str, mid: str) -> bool:
    """`mid` existe en el buzón (cajas vivas + archivo) y lleva `[decisión-dueño]`."""
    import inbox

    def _busca(texto: str) -> bool:
        return any(m.id == mid and inbox.DECISION_RE.search(m.text)
                   for m in inbox.parse(texto))

    def _lee(path: Path) -> bool:
        try:
            return _busca(path.read_text(encoding="utf-8"))
        except OSError:
            return False

    return (any(_lee(Path(root, f"{pm}.md")) for pm in inbox.mailboxes(root))
            or any(_lee(p) for p in Path(root, "archivo").glob("*.md")))


def _validar_citas_ampliacion(root: str, lineas: list[str], ticket: str) -> None:
    """Solo valida la línea con `[decisión-dueño] M-NNN`: esa cita debe existir en el buzón.

    Un `M-NNN` sin esa etiqueta es prosa y se ignora (M-3194): lo que impone la
    regla es `files ⊆ declarados`, no la prosa.
    """
    for linea in lineas:
        excepcion = _EXCEPCION_RE.search(linea)
        if excepcion is None:
            continue
        cited = _M_NNN_RE.search(excepcion.group())
        if cited is None:
            continue
        if not _decision_en_buzon(root, cited.group()):
            raise ValueError(f"registrar-pr no registra el PR: {ticket} cita `{cited.group()}` en los Files, "
                             "pero no existe en el buzón con la etiqueta `[decisión-dueño]`")


def _exigir_files_en_diff(entries: list[dict], root: str, project: str,
                          main: str, head: str,
                          derivados_out: list[str] | None = None) -> None:
    """El diff `main...head` debe caber en la unión de `## Files` de los tickets de la PR.

    Fail-closed al llamarla; comodín cubre la ruta, `/` cubre todo debajo (M-3146).
    TOPE-AL-MERGEAR (M-2): `tope-nucleo.txt` queda exento solo si los blobs
    prueban que solo baja topes y saca excepciones; subir o agregar rechaza.
    FILES-DERIVADOS: un test fuera de Files que importa un módulo declarado se
    acepta y se devuelve en `derivados_out` para que el recibo lo liste aparte.
    """
    from lanzables import _archivos_ticket
    declarados: set[str] = set()
    for entry in entries:
        ticket = entry.get("ticket") or entry["id"].split("--")[0]
        ruta = _ruta_ticket(entry)
        if ruta is None:
            raise ValueError(
                f"registrar-pr no registra el PR: el pedido {entry['id']} no tiene archivo de ticket {ticket}")
        lineas = _lineas_files(ruta)
        if lineas is None:
            raise ValueError(
                f"registrar-pr no registra el PR: el ticket {ticket} no tiene `## Files` (fail-closed)")
        _validar_citas_ampliacion(root, lineas, ticket)
        encontrado, archivos = _archivos_ticket(entry.get("gestion") or "", ticket)
        if not encontrado:
            raise ValueError(
                f"registrar-pr no registra el PR: el ticket {ticket} no tiene archivo en gestión")
        declarados |= archivos
    cambios = {l for l in git(project, "diff", "--name-only", "--no-renames",
                              f"{main}...{head}").splitlines() if l.strip()}
    if _TOPE_NUCLEO in cambios and _tope_nucleo_solo_achica(project, main, head):
        # El flujo ajusta el tope en la PR: ningún dev lo declara en Files.
        # La exención es solo para la bajada; subir o agregar sigue rechazando.
        cambios.discard(_TOPE_NUCLEO)
    # M-3146: `removeprefix('./')` quita solo el prefijo literal; `lstrip('./')`
    # se comía el punto inicial de una ruta oculta y la dejaba sin él. Se aplica
    # a ambos lados: `## Files` puede declarar `./.gitignore` (M-3163) mientras
    # `git diff` entrega `.gitignore`. Una entrada que termina en '/' cubre todo
    # lo que esté debajo, no solo la ruta exacta (carpetas de tests y adapters).
    def cubre(declarado: str, cambio: str) -> bool:
        declarado = declarado.removeprefix("./")
        cambio = cambio.removeprefix("./")
        if declarado.endswith("/"):
            return cambio.startswith(declarado)
        return fnmatch.fnmatchcase(cambio, declarado)

    # FILES-DERIVADOS: se lee el blob del head, nunca el árbol de trabajo, para
    # que el veredicto corresponda al commit exacto que gatea el registro.
    derivados = _derivados_de_files(
        cambios, declarados, cubre, lambda ruta: git(project, "show", f"{head}:{ruta}"))
    if derivados_out is not None:
        derivados_out.extend(derivados)
    sobrantes = sorted(c for c in cambios
                       if not any(cubre(d, c) for d in declarados)
                       and c not in set(derivados))
    if sobrantes:
        raise ValueError(
            "registrar-pr no registra el PR: el diff toca archivos fuera de los `## Files` "
            f"de los tickets de la PR ({', '.join(sobrantes)}). Amplía los `## Files` del ticket "
            "en gestión con un `[decisión-dueño] M-NNN` real en la misma línea del archivo "
            "agregado; no se corre el gate")


def _exigir_files_en_diff_de_pr(root: str, entry: dict, main: str, head: str,
                                derivados_out: list[str] | None = None) -> None:
    """Tickets de la PR (una línea trae varios) → `_exigir_files_en_diff`.

    Los tickets sin `## Files` no entran en la comparación (M-3194); si
    **ninguno** declara Files, se acepta la exención de los legados.
    """
    if entry.get("linea"):
        ids = [d["id"] for d in _line_requests(root, entry["linea"]) if d.get("id")]
    else:
        ids = [entry["id"]]
    entries = [_entry(root, i) for i in ids]
    activos = [e for e in entries if (r := _ruta_ticket(e)) is not None
               and _lineas_files(r) is not None]
    if not activos:
        return
    _exigir_files_en_diff(activos, root, entry["project"], main, head,
                          derivados_out=derivados_out)


def _gate_reutilizado(project: str, pr: int, head: str, main: str,
                      gate_sha: str | None) -> dict | None:
    """Fila `cache`/`sin-regate` si el head ya tiene gate verde sin correr suite.

    Las dos vías que responden antes de encolar son el caché por árbol de
    `gate()` y `_via_sin_regate`; si ninguna responde, None y corre el gate.
    """
    from datetime import datetime
    import gestion
    tree = git(project, "rev-parse", f"{head}^{{tree}}")
    por_arbol = _verdes(project, tree, git=git)
    g = None
    if not por_arbol:
        pasa, g, _detalle = _via_sin_regate(project, pr, head, main, gate_sha=gate_sha)
        if not pasa:
            return None
        # LINEA-GATE-COMBINADO: el head no debe diferir del commit gateado
        # fuera de lo que trajo main desde G (un PR de línea no hereda el
        # verde del último entregado). Si trae archivos ajenos a M, se
        # encola el gate como siempre.
        efectivo = gate_sha or head
        try:
            m = {l for l in git(project, "diff", "--name-only", "--no-renames",
                                 g, main).splitlines() if l.strip()}
            d = {l for l in git(project, "diff", "--name-only", "--no-renames",
                                 efectivo, head).splitlines() if l.strip()}
        except ValueError:
            return None
        if not d <= m:
            return None
    # Cita el gate de origen: la última fila verde con ese árbol o con ese SHA.
    try:
        ruta = Path(gestion.raiz_gestion(project), ".sesiones", "gates.jsonl")
        filas = [json.loads(l) for l in ruta.read_text(encoding="utf-8").splitlines() if l.strip()]
    except OSError:
        filas = []

    def verde(fila):
        return fila.get("resultado") in ("ok", "ok-incremental") and fila.get("sha")

    origen = next((f for f in reversed(filas) if verde(f) and (
        f.get("tree") == tree if por_arbol
        else f.get("sha") == gate_sha and f.get("gate_base") == g)), None)
    fila = {
        "inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
        "proyecto": os.path.basename(os.path.abspath(project)),
        "pr": pr, "sha": head, "tree": tree,
        "resultado": "cache",
        "motivo": "cache-arbol" if por_arbol else "sin-regate",
        "origen": (origen or {}).get("sha") or gate_sha,
    }
    if origen and origen.get("tests"):
        fila["tests"] = origen["tests"]
    if g is not None:
        fila["gate_base"] = g
    elif por_arbol and origen is not None and origen.get("gate_base"):
        fila["gate_base"] = origen["gate_base"]
    return fila


def register_pr(root: str, request_id: str, pr: int, sha: str, *, via_linea: bool = False,
                 sin_rojo: str | None = None) -> dict:
    import inbox
    import despliegue
    import focus
    import pr_watch
    # GATE-FUERA-CANDADO: el gate (suite de minutos), la observación del PR y el
    # cupo (red: gh) corren FUERA del candado; retenerlo aquí frenaba todo el
    # sistema (194 lanzar.py en espera). Dentro solo se revalida y se escribe.
    entry = _entry(root, request_id)
    if entry.get("linea") and not via_linea:
        raise ValueError(
            f"el pedido {request_id} está en la línea {entry['linea']}: no se registra PR por pedido; "
            f"el PM integra y abre un solo PR por línea: python3 {Path(__file__).resolve()} "
            f"registrar-pr {root} --linea {entry['linea']} --pr {pr} --sha {sha}")
    if via_linea and entry.get("linea"):
        _exigir_linea_solo_codigo(root, entry["linea"])
    path = receipt(root, request_id)
    data = json.loads(path.read_text())
    ajenos = [i for i in _pedidos_de_pr(root, pr) if i != request_id
              and (entry.get("linea") is None or _entry(root, i).get("linea") != entry.get("linea"))]
    if ajenos:
        # 2026-11-17 (M-49): MULTI-01 y MULTI-02 registraron el PR 121 y mergear quedó trabado.
        raise ValueError(f"PR #{pr} ya lo registra el pedido {ajenos[0]}; descarta uno de los dos "
                         "o junta los pedidos en una línea")
    observado = _pr_registration(entry, data, pr, sha)
    # Punto 7.1 (auto-sync): el head tiene que contener origin/main. Si atrasa
    # y la fusión no tiene conflicto, se sincroniza la línea con main (merge +
    # push) y se registra el head resultante. Con conflicto se rechaza en
    # segundos con la lista de archivos, sin gate. El pedido suelto no tiene
    # worktree propio del PM para fusionar: mantiene el rechazo con remedio.
    git(entry["project"], "fetch", "origin", "main")
    _traer_revision(entry["project"], pr, observado["pr_head"])
    main = git(entry["project"], "rev-parse", "refs/remotes/origin/main")
    # R3: antes de guardias/gate, baja los topes al tamaño real del head y
    # pushea el commit de ajuste; se gatea y registra ESE head (sin cambios, no hay commit).
    observado = _ajustar_topes_en_linea(root, entry, observado)
    cambia_matriz_harness = _exigir_adapters_en_files(entry, entry["project"], main, observado["pr_head"], root=root)
    via = f"--linea {entry['linea']}" if entry.get("linea") else f"--pedido {request_id}"
    # CONGELA-EN-CODIGO: la PR cuyo diff toque una ruta congelada se rechaza
    # aquí, antes del gate, citando la decisión; exentos el dueño y el que
    # la libera.
    rechazo_congela = _rechazo_congela(entry, entry["project"], main, observado["pr_head"])
    if rechazo_congela is not None:
        raise ValueError(f"registrar-pr no registra el PR #{pr}: {rechazo_congela}; "
                         "espera a que caduque el congelamiento o pide al PO que lo libere; no se corre el gate")
    # FILES-EN-DIFF (M-3121): antes del gate, el diff main...head debe caber en
    # los `## Files` de los tickets de la PR; si sobra algo se nombra y se rechaza.
    # FILES-DERIVADOS: los tests derivados viajan en `observado` y `completar`
    # los escribe en el recibo bajo `files_derivados` (no como Files declarados).
    files_derivados: list[str] = []
    _exigir_files_en_diff_de_pr(root, entry, main, observado["pr_head"],
                                derivados_out=files_derivados)
    if files_derivados:
        observado["files_derivados"] = files_derivados
    # FRONTERA-UNICA: rechaza antes del gate, diciendo regla, archivo y capa destino.
    _exigir_frontera(entry["project"], main, observado["pr_head"])
    if not _ancestor(entry["project"], main, observado["pr_head"]):
        limpia, _, archivos = _previa_fusion(entry["project"], main, observado["pr_head"])
        if not limpia:
            lista = ", ".join(archivos) if archivos else "sin archivos listados"
            raise ValueError(
                f"registrar-pr no registra el PR #{pr}: atrasa origin/main con conflicto "
                f"en ({lista}). Resuélvelo en la línea y repite con `dev_worktree.py "
                f"registrar-pr {root} {via} --pr {pr} --sha <nuevo-head>`; no se corre el gate")
        if not entry.get("linea"):
            raise ValueError(
                f"registrar-pr no registra el PR #{pr}: su head {observado['pr_head'][:12]} no contiene "
                "origin/main. Reubica el pedido con `dev_worktree.py reubicar` y abre el PR desde la rama "
                f"del pedido, después vuelve a registrar con `dev_worktree.py registrar-pr {root} {via} "
                f"--pr {pr} --sha <nuevo-head>`; no se registra")
        observado = _autosincronizar(root, entry, pr, observado)
    # Punto 7.2 (espera por solapamiento): otro PR registrado y abierto sobre
    # los mismos archivos → rechazo rápido sin gate (sin encolar: no se agrega
    # un proceso vivo esperando).
    solapado = _solapado_con_otro_pr(root, entry, entry["project"], pr,
                                     observado["pr_head"], main)
    if solapado is not None:
        otro, solape = solapado
        lista = ", ".join(solape)
        raise ValueError(
            f"registrar-pr no registra el PR #{pr}: solapa archivos con el PR #{otro} registrado "
            f"y abierto (archivos: {lista}): espera el merge de PR {otro} (archivos: {lista}), "
            "sincroniza y re-registra; no se corre el gate")
    try:
        excepcion = _rojo_sin_fix(entry["project"], main, observado["pr_head"],
                                  ticket=entry.get("ticket"), pr=pr, sin_rojo=sin_rojo)
    except ValueError as exc:
        via = f"--linea {entry['linea']}" if entry.get("linea") else f"--pedido {request_id}"
        raise ValueError(f"registrar-pr no registra el PR #{pr}: {exc} Repite con "
                         f"`dev_worktree.py registrar-pr {root} {via} --pr {pr} --sha <nuevo-head>`") from exc
    # REGISTRO-SIN-REGATE (INTEGRAR-REGISTRA): antes de encolar, responden el
    # caché por árbol y `_via_sin_regate` sobre el gate del head registrado
    # antes (re-registro) o, si no hay, del commit entregado.
    reutilizado = _gate_reutilizado(entry["project"], pr, observado["pr_head"], main,
                                    data.get("pr_head") or data.get("commit"))
    if reutilizado is not None:
        # Entrega verde + sync limpia (o árbol ya verde): no corre suite; la
        # fila `cache` cita el gate de origen. La red de lo indirecto es la
        # suite completa de este registro. Se completa en el mismo proceso.
        _registrar_gate(entry["project"], reutilizado)
        reciente = pr_watch.pull_identity(entry["project"], pr)
        return completar(root, request_id, pr=pr, observado=observado, data=data,
                         reciente=reciente, base=main,
                         cupo=despliegue.cupo(entry["project"]),
                         cambia_matriz=cambia_matriz_harness, excepcion=excepcion)
    # GATE-COLA: sin cache, el gate corre en la cola visible; vuelve de
    # inmediato con el id y el worker completa el registro en verde.
    import gate_cola
    pedido = gate_cola.encolar(
        entry["project"], sha=observado["pr_head"], tipo="registro",
        ticket=entry.get("ticket"), pr=pr,
        clase=focus.clase_ticket(_ruta_ticket(entry)), quien=entry.get("pm"),
        etapa=None, gate_base=main, root=root, request_id=request_id,
        observado=observado, data=data, base_previo=data.get("pr_head"),
        excepcion=excepcion)
    return {"id": request_id, "status": "gate-encolado",
            "gate_pedido": pedido["id"], "pr": pr,
            "pr_head": observado["pr_head"]}
def completar(root: str, request_id: str, *, pr: int, observado: dict, data: dict,
                reciente: dict, base: str | None, cupo, cambia_matriz: bool,
                excepcion: str | None = None) -> dict:
    """Fase 2 de registrar-pr: escribe el recibo bajo `launch_lock`.

    La llama `register_pr` (vía rápida con caché) y el worker de la cola
    (tras gate verde). Revalida entrega/head/otro registro; cualquier cambio
    rechaza sin registrar.
    """
    import inbox
    import despliegue
    path = receipt(root, request_id)
    with inbox.launch_lock(root):
        actual = _entry(root, request_id)
        vigente = json.loads(path.read_text())
        if any(vigente.get(key) != actual.get(key) for key in
               ("id", "project", "branch", "base", "gestion", "directory", "session")):
            raise ValueError("la entrega ya no corresponde al lanzamiento; revisa y repite "
                             "registrar-pr; no se registra")
        if vigente.get("status") != "delivered":
            raise ValueError(f"el pedido cambió de estado durante el gate (ahora {vigente.get('status')}); "
                             "revisa y repite registrar-pr; no se registra")
        if vigente != data:
            raise ValueError("el pedido cambió durante el gate; revisa y repite "
                             "registrar-pr; no se registra")
        ajenos = [i for i in _pedidos_de_pr(root, pr) if i != request_id
                  and (actual.get("linea") is None or _entry(root, i).get("linea") != actual.get("linea"))]
        if ajenos:
            raise ValueError(f"PR #{pr} ya lo registra el pedido {ajenos[0]}; descarta uno de los dos "
                             "o junta los pedidos en una línea; no se registra")
        if reciente["pr_head"] != observado["pr_head"]:
            raise ValueError(f"el head del PR #{pr} cambió durante el gate (gateado {observado['pr_head'][:12]}, "
                             f"ahora {reciente['pr_head'][:12]}); revisa el nuevo head y repite registrar-pr; no se registra")
        vigente.update(observado)
        if cambia_matriz:
            vigente["harness_matrix_gate"] = True
        if excepcion is not None:
            vigente["sin_rojo"] = excepcion
        else:
            vigente["rojo"] = {"base": base, "head": observado["pr_head"]}
        vigente["preview_current"] = bool(vigente.get("preview") and vigente["preview"].get("sha") == vigente["pr_head"])
        vigente["cupo_despliegues"] = cupo
        inbox.write_request(str(path), vigente)
        texto = despliegue.aviso(vigente["cupo_despliegues"])
        if texto:
            print(texto, file=sys.stderr)
        fila_error = None
        try:
            _mover_fila_reported(actual.get("gestion"), actual.get("ticket"))
        except ValueError as exc:
            fila_error = exc
        mid = _avisar_pr_al_po(root, actual, vigente)
        if mid:
            print(f"aviso «PR listo» a firmas: {mid}", file=sys.stderr)
        if fila_error is not None:
            raise ValueError(f"registrado (PR #{pr} {observado['pr_head'][:12]}) pero la fila de "
                             f"{actual.get('ticket')} quedó pendiente: {fila_error}. Muévela con: "
                             f"python3 scripts/status.py marcar {actual.get('gestion')} {actual.get('ticket')} reported") from fila_error
        return vigente


def _preview_pr(entry, data, pr, pr_branch, *, require_open=False):
    if "pr" not in data:
        raise ValueError("el PM debe registrar-pr antes del preview")
    number = data["pr"] if pr is None else pr
    observed = _pr_registration(entry, data, number, branch=pr_branch, require_open=require_open)
    if data.get("pr_head", observed["pr_head"]) != observed["pr_head"]:
        raise ValueError("el head del PR cambió; el PM debe registrar-pr tras revisarlo")
    return observed


def _pedidos_de_pr(root: str, pr: int) -> list:
    return [d.get("id") for d in (json.loads(p.read_text()) for p in Path(root, ".lanzar").glob("*.delivery"))
            if d.get("pr") == pr and d.get("status") == "delivered"]


def _pedido_de_pr(root: str, pr: int) -> str:
    found = _pedidos_de_pr(root, pr)
    if len(found) != 1:
        raise ValueError(f"PR #{pr}: {len(found)} entregas pendientes lo registran; usa --pedido")
    return found[0]
