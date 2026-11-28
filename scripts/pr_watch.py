#!/usr/bin/env python3
"""El barrido avisa al PO los PR abiertos/listos, una vez por repositorio, PR y SHA."""
from __future__ import annotations

import datetime
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
from urllib.parse import quote, urlsplit

import gestion
import roles
import inbox
import relay
import umbrales
from dw.nucleo import FINAL, recibos as leer_recibos
from dw.transicion import escribir_estado
import cierre_pr  # noqa: E402

REPOSITORY = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]*/[A-Za-z0-9][A-Za-z0-9_.-]*")
SHA = re.compile(r"[0-9a-f]{40}")


def _gh(repo: str, *args: str) -> str:
    result = subprocess.run(['gh', *args], cwd=repo, capture_output=True, text=True)
    if result.returncode:
        raise ValueError(f"gh {' '.join(args)}: {result.stderr.strip()}")
    return result.stdout


def merged_prs(repo: str, limite: int = 200) -> list[dict]:
    """Puerto de forja: PRs mergeadas a main, para el cierre por título.

    Es la única función que nombra `gh`; el núcleo recibe la lista inyectada.
    Un fallo (sin `gh`, sin red, respuesta ilegible) se deja llegar al núcleo,
    que lo convierte en «no hay cierre nuevo» sin romper la pasada.
    """
    crudo = _gh(repo, 'pr', 'list', '--state', 'merged', '--base', 'main',
                '--json', 'number,title,mergeCommit', '--limit', str(limite))
    datos = json.loads(crudo)
    if not isinstance(datos, list) or any(not isinstance(p, dict) for p in datos):
        raise ValueError('lista de PRs mergeadas inválida')
    return datos


cierre_pr.instalar(merged_prs)  # único cableado del puerto; el núcleo no lo nombra


def _origin_name(url: str) -> str:
    if '://' in url:
        path = urlsplit(url).path
    else:
        match = re.fullmatch(r'(?:[^@:/]+@)?[^:/]+:(.+)', url)
        path = match.group(1) if match else ''
    name = path.strip('/').removesuffix('.git')
    if not REPOSITORY.fullmatch(name):
        raise ValueError('origin no identifica un repositorio owner/name')
    return name


def pull_identity(repo: str, number: int, *, require_open: bool = False) -> dict:
    """Identidad observada del PR contra main en el repositorio de origin."""
    if not isinstance(number, int) or isinstance(number, bool) or number < 1:
        raise ValueError('PR inválido')
    origin = subprocess.run(['git', '-C', repo, 'config', '--get', 'remote.origin.url'],
                            capture_output=True, text=True)
    if origin.returncode:
        raise ValueError('no se pudo verificar origin')
    expected = _origin_name(origin.stdout.strip())
    name = _gh(repo, 'repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner').strip()
    if not REPOSITORY.fullmatch(name) or name.lower() != expected.lower():
        raise ValueError('GitHub devolvió un repositorio distinto de origin')
    pr = json.loads(_gh(repo, 'api', f'repos/{name}/pulls/{number}'))
    if not isinstance(pr, dict):
        raise ValueError('respuesta de PR inválida')
    if require_open and (pr.get('state') != 'open' or pr.get('merged') is True):
        raise ValueError('el PR ya no está abierto para revisión')
    base, head = pr.get('base') or {}, pr.get('head') or {}
    if any(not isinstance(value, dict) for value in (base, head)):
        raise ValueError('PR sin base/head verificable')
    if any(not isinstance(value.get('repo'), dict) for value in (base, head)):
        raise ValueError('PR sin repositorio verificable')
    url = urlsplit(pr.get('html_url') or '')
    if (pr.get('number') != number or not isinstance(pr.get('number'), int)
            or isinstance(pr.get('number'), bool)
            or base.get('ref') != 'main' or (base.get('repo') or {}).get('full_name') != name
            or (head.get('repo') or {}).get('full_name') != name
            or not isinstance(head.get('ref'), str) or not head['ref']
            or not isinstance(head.get('sha'), str) or not SHA.fullmatch(head['sha'])
            or url.scheme != 'https' or not url.netloc
            or url.path.rstrip('/') != f'/{name}/pull/{number}'):
        raise ValueError('PR no corresponde al número/repositorio/main o carece de head verificable')
    return dict(pr=number, pr_repo=name, pr_branch=head['ref'], pr_head=head['sha'])


def _pulls(repo: str, expected: str) -> tuple[str, list[dict]]:
    name = _gh(repo, 'repo', 'view', '--json', 'nameWithOwner', '--jq', '.nameWithOwner').strip()
    if not REPOSITORY.fullmatch(name) or name.lower() != expected.lower():
        raise ValueError('GitHub devolvió un repositorio distinto de origin o sin identidad válida')
    pages = json.loads(_gh(repo, 'api', '--paginate', '--slurp',
                          f'repos/{name}/pulls?state=open&base=main&per_page=100'))
    if not isinstance(pages, list) or any(not isinstance(page, list) for page in pages):
        raise ValueError('respuesta de PRs paginada inválida')
    found = []
    for page in pages:
        for pr in page:
            if not isinstance(pr, dict):
                raise ValueError('PR sin objeto de datos')
            if pr.get('state') == 'closed' or pr.get('draft') is True:
                continue
            base = pr.get('base') or {}
            if base.get('ref') != 'main':
                continue
            number, head, url = pr.get('number'), pr.get('head') or {}, pr.get('html_url')
            if (pr.get('state') != 'open' or pr.get('draft') is not False
                    or not isinstance(number, int) or isinstance(number, bool) or number < 1
                    or not isinstance(pr.get('title'), str) or not isinstance(url, str)
                    or not isinstance(head.get('sha'), str) or not SHA.fullmatch(head['sha'])
                    or (base.get('repo') or {}).get('full_name') != name):
                raise ValueError('PR sin identidad, estado o repositorio verificable')
            parsed = urlsplit(url)
            if parsed.scheme != 'https' or not parsed.netloc or parsed.path.rstrip('/') != f'/{name}/pull/{number}':
                raise ValueError('URL del PR no corresponde al repositorio y número')
            found.append(pr)
    return name, found


def _already_delivered(root: Path, token: str) -> bool:
    if any(token in message.text for message in inbox.messages(str(root), roles.po(str(root)))):
        return True
    for path in (root/'archivo').glob('*.md'):
        match = inbox.ARCHIVED.fullmatch(path.name)
        if match and match.group('pm') == roles.po(str(root)):
            if any(token in message.text for message in inbox.parse(path.read_text())):
                return True
    return False


def _aviso_pr_ya_emitido(root: Path, token: str) -> bool:
    """AVISO-ACCIONABLE: «PR listo» ya llegó a alguna firma con este token por head.

    `registrar-pr` avisa a las firmas de `politica`, no siempre al buzón PO que
    mira `_already_delivered`: buscar solo en PO duplicaba el mismo hecho.
    """
    return _already_delivered(root, token) or any(
        token in message.text
        for buzon in inbox.mailboxes(str(root))
        for message in inbox.messages(str(root), buzon))


def _pulls_de_entrega(repo: str, name: str, delivery: dict) -> list[dict]:
    """PR registrado (o rama de la entrega histórica), validado; UNA consulta."""
    number = delivery.get('pr')
    branch = delivery.get('branch')
    # Se valida contra la rama registrada en el recibo, no contra el prefijo:
    # valen tanto las ramas nuevas (dev/<pedido>) como las anteriores al
    # 2026-11-11; ambas se resuelven igual.
    if not isinstance(branch, str) or not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._/-]*', branch):
        raise ValueError('entrega sin rama administrada')
    if number is not None:
        if not isinstance(number, int) or isinstance(number, bool) or number < 1:
            raise ValueError('número de PR inválido en entrega')
        candidates = [json.loads(_gh(repo, 'api', f'repos/{name}/pulls/{number}'))]
    else:
        head = quote(f"{name.split('/')[0]}:{branch}", safe='')
        pages = json.loads(_gh(repo, 'api', '--paginate', '--slurp',
                              f'repos/{name}/pulls?state=closed&head={head}&base=main&per_page=100'))
        if not isinstance(pages, list) or any(not isinstance(page, list) for page in pages):
            raise ValueError('respuesta de cierres paginada inválida')
        candidates = [pr for page in pages for pr in page]
    validados = []
    for pr in candidates:
        if not isinstance(pr, dict):
            raise ValueError('cierre sin objeto PR')
        base, head = pr.get('base') or {}, pr.get('head') or {}
        num = pr.get('number')
        if (not isinstance(num, int) or isinstance(num, bool) or num < 1
                or (number is not None and num != number)
                or base.get('ref') != 'main' or (base.get('repo') or {}).get('full_name') != name
                or head.get('ref') != delivery.get('pr_branch', branch)):
            raise ValueError('PR de cierre no corresponde a la entrega/repositorio')
        url = urlsplit(pr.get('html_url') or '')
        if url.scheme != 'https' or not url.netloc or url.path.rstrip('/') != f'/{name}/pull/{num}':
            raise ValueError('URL inválida del PR de cierre')
        validados.append(pr)
    if len(validados) > 1:
        raise ValueError('más de un PR de cierre para la misma entrega; requiere revisión')
    return validados


def _merge_sha(repo: str, pr: dict) -> str:
    """SHA del merge en main que `cerrar --integrado` necesita."""
    sha = pr.get('merge_commit_sha')
    if isinstance(sha, str) and SHA.fullmatch(sha):
        return sha
    main = subprocess.run(['git', '-C', repo, 'rev-parse', '--verify', 'refs/remotes/origin/main'],
                          capture_output=True, text=True)
    return main.stdout.strip() if main.returncode == 0 else '<SHA-origin-main-actual>'


def _cerrar_por_chokepoint(root: Path, data: dict, pr: dict, sha: str) -> tuple[bool, str]:
    """Delega en dw.cierre.close: retira worktree/rama y persiste el estado."""
    from dw import cierre
    request = data['id']
    try:
        cierre.close(str(root), request, sha, "", synchronize=True)
        return True, f"MERGED #{pr['number']} → cerrado por cierre.close {request}"
    except (ValueError, OSError, KeyError, TypeError, AttributeError, ImportError) as exc:
        return False, f"MERGED #{pr['number']} → cierre.close falló ({exc}); se conserva el aviso"


def _descartar_por_chokepoint(root: Path, data: dict, pr: dict) -> tuple[bool, str]:
    """Delega en dw.cierre.descartar: mismo retiro y mismo motivo del cauce."""
    from dw import cierre
    motivo = f'PR #{pr["number"]} cerrada sin merge'
    request = data['id']
    try:
        cierre.descartar(str(root), request, motivo, "")
        return True, f"CLOSED #{pr['number']} sin merge → descartado por descartar {request}"
    except (ValueError, OSError, KeyError, TypeError, AttributeError, ImportError) as exc:
        return False, f"CLOSED #{pr['number']} sin merge → descartar falló ({exc}); se conserva"


def _reciente(merged_at, gracia_min: float | None = None) -> bool:
    """Un merge de hace menos de la gracia (umbrales.gracia_cierre_min) no es un cierre pendiente: `mergear` (o el PO
    a mano) lo está cerrando. Del 9 al 13 nov fueron 61 recordatorios al mismo PO que mergeaba."""
    if gracia_min is None:
        gracia_min = umbrales.POR_DEFECTO["gracia_cierre_min"]
    from datetime import datetime, timezone
    try:
        cuando = datetime.fromisoformat(str(merged_at).replace('Z', '+00:00'))
    except ValueError:
        return False
    return (datetime.now(timezone.utc) - cuando).total_seconds() < gracia_min * umbrales.SEG_POR_MIN


def _minutos_iso(texto: str, today: datetime.datetime) -> float | None:
    """Minutos entre un timestamp ISO (o Z) y `today`, o None si ilegible."""
    try:
        momento = datetime.datetime.fromisoformat(str(texto).replace('Z', '+00:00'))
    except ValueError:
        return None
    if momento.tzinfo is None:
        momento = momento.replace(tzinfo=today.tzinfo)
    return (today - momento).total_seconds() / umbrales.SEG_POR_MIN


def pedidos_vivos_por_linea(root: str) -> dict[str, list[dict]]:
    """Única unión `launch_records` × nombre de línea, con pedidos vivos.

    Un registro cuenta solo si su pedido sigue vivo. Con recibo, basta que su
    `status` no sea final (`FINAL`). Sin recibo, rige UN SOLO criterio,
    la MISMA fuente del cupo (`wake_nucleo.vivos_en`):
    `vivo_para(estado_pedido(entry, root), cupo=True)`. Ese predicado ya cubre
    el arranque (pedido lanzado, sin fila de sesión aún: `activas` lo cuenta)
    y retira al pedido muerto sin entregar (PEDIDO-SIN-RECIBO). La existencia
    del worktree (`directory`) NO da vida: se retiene tras el cierre y dejaría
    110 pedidos terminales bloqueando líneas y solapando Files (regresión de
    la PR 365, PEDIDO-VIVO-UNICO). La comparten `lanzables` (solape de Files)
    y `lineas_quietas` (actividad de la línea), para que un nombre reabierto
    no herede pedidos muertos (SOLAPE-SIN-HISTORIA).
    """
    from wake_nucleo import estado_pedido, vivo_para  # perezoso: wake_nucleo importa inbox
    por_linea: dict[str, list[dict]] = {}
    recibos_por_id = {pid: datos for pid, datos, _ in leer_recibos(root)}
    for entry in inbox.launch_records(root):
        nombre = entry.get("linea")
        if not nombre:
            continue
        pid = entry.get("id")
        recibo = recibos_por_id.get(pid) if pid else None
        if recibo is not None:
            if recibo.get("status") in FINAL:
                continue
        # Sin recibo, «el dev corre» lo decide UN solo predicado: el cupo.
        # `estado_pedido` ya mira la sesión/claim del arranque; el worktree no
        # se consulta (PEDIDO-VIVO-UNICO: su existencia no prueba vida).
        elif not vivo_para(estado_pedido(entry, root), cupo=True):
            continue
        por_linea.setdefault(nombre, []).append(entry)
    return por_linea


def lineas_quietas(root: str, today: datetime.datetime, db,
                   pendientes: list[tuple[str, object]]) -> list[tuple[str, str, float, str, tuple | None]]:
    """(linea, pm, minutos, sha, registro) abiertas sin dev de su línea, sin espera del dueño y sin movimiento.

    `registro` es (pr, motivo) del último rechazo local de `registrar-pr` de la
    línea (fila de gates.jsonl / su cola), o None. Señales ya disponibles, sin
    consultas a GitHub: el mtime del recibo (donde se escriben
    entrega/commit/gate/firma), la `fecha` del recibo terminal y de la línea, y
    los mensajes de personas que nombren la línea o su ticket. Un
    `[decisión-dueño]` o escalada sin respuesta deja la línea fuera: esa espera
    la mide el indicador de MEJORA-CICLO, no este aviso. Lo consume
    `inbox._oportunidades` desde su import diferido (inbox importa pr_watch).
    """
    corriendo = inbox._devs_corriendo(root, db)
    ocupados = {t for ts in corriendo.values() for t in ts}
    try:
        vivos_por_linea = pedidos_vivos_por_linea(root)
    except Exception:
        vivos_por_linea = {}
    # Un solo barrido de buzones por barrido, indexado por clave (línea/rama/ticket).
    # Antes se releían todos los mensajes de todos los buzones por cada línea.
    por_linea = []
    todas: set[str] = set()
    for linea in inbox._lineas_abiertas(root):
        nombre = linea.get('linea') or linea.get('branch') or '?'
        vivos = vivos_por_linea.get(nombre, [])
        tickets = {e["id"] for e in vivos if e.get("id")}
        activos = {e.get('ticket') for e in vivos}
        claves = {str(nombre), str(linea.get('branch') or '')} | tickets
        claves.discard('')
        por_linea.append((linea, nombre, tickets, claves, activos))
        todas |= claves
    indice: dict[str, list[tuple[str, object, float | None]]] = {clave: [] for clave in todas}
    if todas:
        for buzon in inbox.mailboxes(root):
            for mensaje in inbox.messages(root, buzon):
                if mensaje.sender in inbox.SISTEMA or mensaje.sender == 'pr-watch':
                    continue
                edad = inbox._minutos(mensaje.sent, today)
                for clave in todas:
                    if clave in mensaje.text:
                        indice[clave].append((buzon, mensaje, edad))
    # LINEA-QUIETA-CON-PR: un `registrar-pr` rechazado deja el recibo sin `pr`,
    # pero la corrida del registro sí deja fila en `.sesiones/gates.jsonl` (y en
    # su cola). Mismo dato local, sin gh: se leen UNA vez y se emparejan por
    # rama, pedido/ticket, SHA o número de PR de la línea.
    sesiones = os.path.join(os.path.dirname(os.path.abspath(root)), '.sesiones')
    import gate_cola, lanzar  # el estado vigente lo da la cola; los pedidos, su único lector
    cola = gate_cola._leer(os.path.dirname(os.path.abspath(root)))
    vigentes = {p.get('id'): p.get('estado') for p in cola}
    pedidos = lanzar._load_queue(str(root))
    filas_registro: list[dict] = []
    for archivo in ('gates.jsonl', 'gate-cola.jsonl'):
        try:
            with open(os.path.join(sesiones, archivo), encoding='utf-8') as f:
                crudas = f.read().splitlines()
        except (OSError, UnicodeError):
            continue
        for cruda in crudas:
            try:
                fila = json.loads(cruda)
            except ValueError:
                continue
            if isinstance(fila, dict):
                filas_registro.append(fila)
    quietas: list[tuple[str, str, float, str, tuple[int, str] | None]] = []
    for linea, nombre, tickets, claves, activos in por_linea:
        pm = linea.get('pm') or '?'
        if activos & ocupados:  # un dev vivo DE ESTA línea la exime; otro pedido del PM no
            continue
        if any(buz == pm and any(clave in mensaje.text for clave in claves)
               for buz, mensaje in pendientes):
            continue
        minutos: list[float] = []
        sin_integrar = ''
        ids_linea = {pid for pid in tickets if isinstance(pid, str)}
        tickets_linea = {t for t in activos if isinstance(t, str)} | {
            pid.split('--')[0] for pid in ids_linea}
        shas_linea: set[str] = set()
        prs_linea: set[int] = set()
        pr_linea = linea.get('pr')
        if isinstance(pr_linea, int) and not isinstance(pr_linea, bool):
            prs_linea.add(pr_linea)
        for _pid, recibo, path in leer_recibos(root):
            if recibo.get('linea') != nombre and recibo.get('id') not in tickets:
                continue
            pid = recibo.get('id')
            if isinstance(pid, str):
                ids_linea.add(pid)
                tickets_linea.add(pid.split('--')[0])
            ticket = recibo.get('ticket')
            if isinstance(ticket, str):
                tickets_linea.add(ticket)
            for clave in ('commit', 'pr_head', 'linea_integrada'):
                valor = recibo.get(clave)
                if isinstance(valor, str) and valor:
                    shas_linea.add(valor)
            pr_recibo = recibo.get('pr')
            if isinstance(pr_recibo, int) and not isinstance(pr_recibo, bool):
                prs_linea.add(pr_recibo)
            if recibo.get('status') == 'delivered' and not recibo.get('linea_integrada'):
                sin_integrar = (recibo.get('commit') or recibo.get('pr_head') or '')[:12]
            if recibo.get('status') in FINAL and recibo.get('fecha'):
                edad = _minutos_iso(recibo['fecha'], today)
            else:
                try:
                    edad = (today.timestamp() - path.stat().st_mtime) / umbrales.SEG_POR_MIN
                except OSError:
                    edad = None
            if edad is not None and edad >= 0:
                minutos.append(edad)
        if linea.get('fecha'):
            edad = _minutos_iso(linea['fecha'], today)
            if edad is not None and edad >= 0:
                minutos.append(edad)
        vistos: set[int] = set()
        for clave in claves:
            for _buz, mensaje, edad in indice.get(clave, ()):
                if id(mensaje) in vistos:
                    continue
                vistos.add(id(mensaje))
                if edad is not None and edad >= 0:
                    minutos.append(edad)
        claves_linea = {c for c in ({str(nombre), f'pm/{nombre}', str(linea.get('branch') or '')} | tickets_linea | ids_linea | shas_linea | prs_linea) if c}
        if any(vigentes.get(p.get('id')) in gate_cola.VIVOS and claves_linea & {v for v in (p.get('ticket'), p.get('request_id'), p.get('linea'), p.get('pr')) if isinstance(v, (str, int)) and not isinstance(v, bool)} for p in cola):
            continue
        if any(d.get('status') in ('pending', 'launching') and (d.get('linea') == nombre or d.get('ticket') in tickets_linea) for d in pedidos):
            continue
        if linea.get('project') and linea.get('branch'):
            try:
                ct = int(subprocess.check_output(['git', '-C', str(linea['project']), 'log', '-1', '--format=%ct', f"refs/heads/{linea['branch']}"], stderr=subprocess.DEVNULL, text=True, timeout=5))
                minutos.append((today.timestamp() - ct) / umbrales.SEG_POR_MIN)
            except (ValueError, OSError, subprocess.SubprocessError):
                pass
        if not minutos:
            continue
        quieto = min(minutos)
        if quieto > umbrales.LINEA_QUIETA_MIN:
            registro: tuple[int, str] | None = None
            for fila in filas_registro:
                estado = fila.get('estado') or fila.get('resultado')
                if estado in ('ok', 'ok-incremental', 'cache', 'verde') or estado in gate_cola.VIVOS or vigentes.get(fila.get('id')) in gate_cola.VIVOS:
                    continue
                if fila.get('etapa') not in (None, 'registro', 'rojo-sin-fix'):
                    continue
                pr = fila.get('pr')
                if not isinstance(pr, int) or isinstance(pr, bool) or pr < 1:
                    continue
                observado = fila.get('observado') if isinstance(fila.get('observado'), dict) else {}
                datos = fila.get('data') if isinstance(fila.get('data'), dict) else {}
                rama_fila = fila.get('rama') or fila.get('branch') or observado.get('pr_branch')
                candidatas = {v for v in (rama_fila, fila.get('ticket'), fila.get('request_id'),
                                          datos.get('linea'), fila.get('sha'), fila.get('head'), pr)
                              if isinstance(v, (str, int)) and not isinstance(v, bool)}
                if not claves_linea & candidatas:
                    continue
                motivo = (fila.get('detalle') or fila.get('motivo')
                          or '; '.join(f for f in (fila.get('fallos') or []) if isinstance(f, str))
                          or estado or 'sin motivo')
                if not isinstance(motivo, str):
                    motivo = str(motivo)
                registro = (pr, motivo.strip() or 'sin motivo')  # la última fila gana
            quietas.append((nombre, pm, quieto, sin_integrar, registro))
    return quietas


def oportunidades_lineas_quietas(root: str, today, db, pendientes):
    """Avisos al PM de cada línea, con firma estable `linea-quieta:<línea>`."""
    quietas = lineas_quietas(root, today, db, pendientes)
    items = []
    for nombre, pm, quieto, sha, registro in quietas:
        if registro:
            pr, motivo = registro
            accion = f"PR {pr} rechazada en registro: {motivo}; re-registra o resuelve el rechazo"
        else:
            accion = (f"entrega {sha} sin integrar: revisa, integra o relanza con `--retry`" if sha
                      else "revisa la línea: sin dev, sin gate ni pedido en cola; si ya no sirve, descártala por el cauce")
        items.append((f"línea quieta: {nombre} (PM {pm}) hace {quieto:.0f} min sin dev ni movimiento. "
                      f"{accion}", f"linea-quieta:{nombre}", pm))
    flags = [f"lineas quietas por PM: " + ", ".join(
        f"{pm} {sum(q[1] == pm for q in quietas)}" for pm in sorted({q[1] for q in quietas}))] if quietas else []
    return items, flags


def comando_cierre(repo: str, root: Path, request: str, sha: str, linea: str | None = None) -> str:
    """Cómo cierra el PO esta entrega (punto único: resuelve el ejecutable del proyecto)."""
    objetivo = ('--linea', str(linea)) if linea else ('--pedido', request)
    return relay.cita_para(repo, 'dev_worktree', 'cerrar', str(root), *objetivo,
                           '--integrado', sha, '--sincronizar')


def _pending_closures(repo: str, root: Path, name: str, gracia_min: float | None = None,
                      done: list[str] | None = None):
    """Cierra por el chokepoint o deja el aviso; nunca escribe el status a mano."""
    if done is None:
        done = []
    if gracia_min is None:
        gracia_min = umbrales.leer(repo)["gracia_cierre_min"]
    ilegibles: list = []
    for _pid, data, path in leer_recibos(str(root), ilegibles):
        try:
            request = path.stem
            if (data.get('id') != request
                    or Path(data.get('project', '')).resolve() != Path(repo).resolve()
                    or not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._-]*', request)):
                raise ValueError('identidad de entrega inválida')
            if data.get('status') == 'closed':
                preview = data.get('preview')
                if not preview:
                    continue
                import preview_process
                if not preview_process.alive(preview):
                    continue
            estado_recibo = data.get('status')
            cerrados = _pulls_de_entrega(repo, name, data)
            pr = cerrados[0] if cerrados else None
            cerrado = pr is not None and pr.get('state') == 'closed'
            mergeado = cerrado and bool(pr.get('merged_at'))
            reciente = mergeado and _reciente(pr.get('merged_at'), gracia_min)
            sha = _merge_sha(repo, pr) if pr is not None else ''
            # Un merge en la gracia lo está cerrando `mergear`/el PO: no se
            # adelanta. El resto de PRs terminales pasan por el cierre real.
            if (cerrado and not reciente and estado_recibo == 'delivered'
                    and 'pr' in data):
                if mergeado:
                    if data.get('linea'):
                        continue  # la recoge el barrido: ni aviso manual ni status escrito
                    exito, detalle = _cerrar_por_chokepoint(root, data, pr, sha)
                    done.append(detalle)
                    if exito:
                        continue
                    # Falló el cierre real: cae al aviso para que el PO lo cierre.
                else:
                    exito, detalle = _descartar_por_chokepoint(root, data, pr)
                    done.append(detalle)
                    continue
            if not mergeado or reciente:
                continue
            command = comando_cierre(repo, root, request, sha)
            token = f"[cierre:{name}#{pr['number']}@{request}]"
            text = (f"Cierre pendiente tras merge: {pr['html_url']}; pedido {request}, "
                    f"recibo {estado_recibo}. El PO debe verificar y cerrar preview/worktree "
                    f"por el flujo único: {command}. Si falla, conserva la entrega y registra el bloqueo; "
                    f"no uses unlock/remove/branch manuales. {token}")
            yield token, text, None
        except (OSError, ValueError, KeyError, TypeError, AttributeError, ImportError) as exc:
            yield None, None, f'Cierre {path.name}: no verificable; se conserva: {exc}'
    for path in ilegibles:
        yield None, None, f'Cierre {path.name}: no verificable; se conserva: JSON ilegible'


def scan(repo: str) -> list[str]:
    """No crea buzones. Un fallo se informa y queda reintentable en el próximo barrido."""
    root = Path(gestion.inbox_root(repo))
    if not root.is_dir():
        return [f'PRs: buzón ausente: {root}']
    try:
        origin = subprocess.run(['git', '-C', repo, 'config', '--get', 'remote.origin.url'],
                                capture_output=True, text=True)
        if origin.returncode == 1:  # repos locales, incluidos los fixtures del barrido
            return []
        if origin.returncode:
            raise ValueError(f'no se pudo consultar origin: {origin.stderr.strip()}')
        if not origin.stdout.strip():
            return []
        with (root/'.pr-watch.lock').open('a+') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            name, pulls = _pulls(repo, _origin_name(origin.stdout.strip()))
            path = root/'.pr-watch.json'
            state = json.loads(path.read_text()) if path.exists() else {'notified': []}
            keys = state.get('notified') if isinstance(state, dict) else None
            if not isinstance(keys, list) or any(not isinstance(key, str) for key in keys):
                raise ValueError('estado de notificaciones de PR inválido; se conserva para revisión')
            seen = set(keys)
            done = []
            for pr in pulls:
                sha = pr['head']['sha']
                token = f"[pr:{name}#{pr['number']}@{sha}]"
                if token in seen:
                    continue
                # AVISO-ACCIONABLE: con el token por head ya avisado por
                # registrar-pr no se envía el mismo «PR listo» dos veces.
                # Sin ese aviso (PM abrió la PR sin registrar) sí se rescata.
                if _aviso_pr_ya_emitido(root, token):
                    done.append(f"PR #{pr['number']} {sha}: aviso previo recuperado; sin duplicar")
                    seen.add(token)
                    escribir_estado(str(path), {'notified': sorted(seen)})
                    continue
                mid = inbox.send(str(root), roles.po(str(root)), 'pr-watch',
                    f"[encargo] PR listo para revisión: {pr['html_url']} — {pr['title']}. "
                    f"HEAD {sha}. Revisa checks y evidencia, prepara localhost y explica los cambios "
                    f"si es revisable en navegador. Este aviso no autoriza el merge. {token}")
                done.append(f"PR #{pr['number']} {sha}: PO avisado ({mid})")
                seen.add(token)
                escribir_estado(str(path), {'notified': sorted(seen)})
            for token, message, error in _pending_closures(repo, root, name, done=done):
                if error:
                    done.append(error)
                    continue
                if token in seen:
                    continue
                if not _already_delivered(root, token):
                    mid = inbox.send(str(root), roles.po(str(root)), 'pr-watch', '[encargo] ' + message)
                    done.append(f'Cierre pendiente: PO avisado ({mid}) {token}')
                else:
                    done.append(f'Cierre pendiente: aviso previo recuperado {token}')
                seen.add(token)
                escribir_estado(str(path), {'notified': sorted(seen)})
            return done
    except (OSError, ValueError, TypeError, AttributeError) as exc:
        return [f'PRs: consulta/aviso falló; se reintentará: {exc}']
