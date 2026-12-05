#!/usr/bin/env python3
"""El barrido avisa al PO los PR abiertos/listos, una vez por repositorio, PR y SHA."""
from __future__ import annotations

from core import main as refmain
import datetime
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
from urllib.parse import quote, urlsplit

import core.config as gestion
import core.roles as roles
import messaging.mailbox as inbox
import messaging.routing as ruteo
from core import turn
import core.thresholds as umbrales
from worktree.state import FINAL, Espera, fallo, recibos as leer_recibos
from messaging.store import escribir_estado
import board.pr_close as cierre_pr  # noqa: E402
from core.records import estado_pedido, vivo_para  # CORTE-CAPAS-BOARD: capa 0

REPOSITORY = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]*/[A-Za-z0-9][A-Za-z0-9_.-]*")
SHA = re.compile(r"[0-9a-f]{40}")


def _nombre_de_github(repo: str) -> str | None:
    """owner/name del remoto de GitHub, o None si no lo es (vía anterior)."""
    origin = subprocess.run(['git', '-C', repo, 'config', '--get', 'remote.origin.url'],
                            capture_output=True, text=True)
    if origin.returncode:
        return None
    url = origin.stdout.strip()
    if '://' in url:
        host = urlsplit(url).netloc.rsplit('@', 1)[-1].split(':', 1)[0]
    else:
        m = re.match(r'(?:[^@:/]+@)?([^:/]+):', url)
        host = m.group(1) if m else ''
    if host.lower() not in ('github.com', 'www.github.com'):
        return None
    try:
        return _origin_name(url)
    except ValueError:
        return None


def _gh(repo: str, *args: str) -> str:
    # El nombre ya está en el remoto: un solo punto evita el `gh repo view`
    # (GraphQL) de pull_identity, _pulls y despliegue._repo a la vez.
    if args[:2] == ('repo', 'view'):
        nombre = _nombre_de_github(repo)
        if nombre:
            return nombre + '\n'
    result = subprocess.run(['gh', *args], cwd=repo, capture_output=True, text=True)
    if result.returncode:
        stderr = result.stderr.strip()
        if 'rate limit' in stderr.lower():
            lineas = [linea for linea in stderr.splitlines() if linea.strip()]
            raise Espera(f"gh {' '.join(args)}: {stderr}", tipo='transitorio',
                         de=lineas[0] if lineas else '')
        raise fallo(f"gh {' '.join(args)}", stderr)
    return result.stdout


def gh(repo: str, *args: str) -> str:
    """Envoltorio público de `_gh` para los comandos de GitHub del núcleo."""
    return _gh(repo, *args)


def merged_prs(repo: str, limite: int = 200) -> list[dict]:
    """Puerto de forja: PRs mergeadas a main, para el cierre por título.

    Es la única función que nombra `gh`; el núcleo recibe la lista inyectada.
    Un fallo (sin `gh`, sin red, respuesta ilegible) se deja llegar al núcleo,
    que lo convierte en «no hay cierre nuevo» sin romper la pasada.
    """
    crudo = _gh(repo, 'pr', 'list', '--state', 'merged', '--base', refmain.NOMBRE,
                '--json', 'number,title,mergeCommit', '--limit', str(limite))
    datos = json.loads(crudo)
    return _validar_lista(datos)


def _validar_lista(datos) -> list[dict]:
    """Validación en el binario (RUST-63, puente): lista de objetos o ValueError.

    La sonda (`gh`) sigue aquí; la decisión cruza el puente. La respuesta
    vuelve intacta: el cierre por título (`board/pr_close.py`) lee `number`,
    `title` y `mergeCommit.oid` del dict original.
    """
    from core import rust_puente
    try:
        respuesta = rust_puente.llamar("motor", {"op": "pr.lista_mergeadas",
                                                 "respuesta": datos})
    except Exception as exc:
        raise ValueError(f'lista de PRs mergeadas inválida: {exc}') from exc
    prs = respuesta.get("prs")
    if not isinstance(prs, list):
        raise ValueError('lista de PRs mergeadas inválida')
    return prs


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


def origin_name(url: str) -> str:
    """Envoltorio público de `_origin_name`: owner/name del remoto."""
    return _origin_name(url)


def dueno_de(data: dict) -> str | None:
    """Login del dueño del repositorio: el `owner` de `owner/name`.

    El recibo de una PR registrada ya trae `pr_repo`; sin ese dato no se
    inventa identidad (fail closed, sin consultas a `git`).
    """
    nombre = data.get('pr_repo') if isinstance(data, dict) else None
    if isinstance(nombre, str) and '/' in nombre:
        return nombre.split('/', 1)[0] or None
    return None


def _fecha_utc(texto):
    """Fecha ISO de GitHub en UTC, o None si es ilegible (fail closed)."""
    if not isinstance(texto, str) or not texto.strip():
        return None
    try:
        momento = datetime.datetime.fromisoformat(texto.strip().replace('Z', '+00:00'))
    except ValueError:
        return None
    if momento.tzinfo is None:
        return None
    return momento.astimezone(datetime.timezone.utc)


def comentario_merge(repo: str, number: int, dueno: str) -> dict | None:
    """Único lector del «/merge» del dueño, atado al head que vio (M-2571).

    Una sola consulta: `gh pr view <n> --json comments,commits`. Cuenta un
    comentario solo si su cuerpo, sin espacios, es exactamente `/merge`; su
    `author.login` es el dueño del repositorio (`dueno_de`); y su `createdAt`
    es posterior al `committedDate` del último commit de la PR. Un push
    posterior mueve ese último commit y deja la señal sin valor: hace falta un
    `/merge` nuevo. Cualquier duda (datos raros, sin URL, fechas ilegibles)
    cuenta como no: fail closed, sin merge ni comentario. Devuelve el
    comentario —con su URL— o None. Un rate-limit ya alza `Espera` desde `_gh`.
    """
    if (not isinstance(number, int) or isinstance(number, bool) or number < 1
            or not isinstance(dueno, str) or not dueno.strip()):
        return None
    datos = json.loads(gh(repo, 'pr', 'view', str(number), '--json', 'comments,commits'))
    if not isinstance(datos, dict):
        return None
    comentarios, commits = datos.get('comments'), datos.get('commits')
    if not isinstance(comentarios, list) or not isinstance(commits, list) or not commits:
        return None
    ultimo = commits[-1]
    if not isinstance(ultimo, dict):
        return None
    cabeza = _fecha_utc(ultimo.get('committedDate'))
    if cabeza is None:
        return None
    esperado = dueno.strip().lower()
    for comentario in comentarios:
        if not isinstance(comentario, dict):
            return None  # duda: fail closed
        cuerpo = comentario.get('body')
        if not isinstance(cuerpo, str) or re.sub(r'\s+', '', cuerpo) != '/merge':
            continue
        autor = comentario.get('author') or {}
        login = autor.get('login') if isinstance(autor, dict) else None
        if not isinstance(login, str) or login.strip().lower() != esperado:
            continue
        creado = _fecha_utc(comentario.get('createdAt'))
        url = comentario.get('url')
        if (creado is None or creado <= cabeza
                or not isinstance(url, str) or not url.startswith('https://')):
            continue
        return dict(comentario)
    return None


def comentar(repo: str, number: int, texto: str) -> str:
    """Comentario en la PR por el mismo `gh` del núcleo (sin segunda puerta)."""
    return gh(repo, 'pr', 'comment', str(number), '--body', texto)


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
            or base.get('ref') != refmain.NOMBRE or (base.get('repo') or {}).get('full_name') != name
            or (head.get('repo') or {}).get('full_name') != name
            or not isinstance(head.get('ref'), str) or not head['ref']
            or not isinstance(head.get('sha'), str) or not SHA.fullmatch(head['sha'])
            or url.scheme != 'https' or not url.netloc
            or url.path.rstrip('/') != f'/{name}/pull/{number}'):
        raise ValueError('PR no corresponde al número/repositorio/main o carece de head verificable')
    titulo = pr.get('title')
    if not isinstance(titulo, str) or not titulo.strip():
        raise ValueError('PR sin título verificable')
    return dict(pr=number, pr_repo=name, pr_branch=head['ref'], pr_head=head['sha'],
                pr_title=titulo)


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
            if base.get('ref') != refmain.NOMBRE:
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


_pulls_real = _pulls  # los dobles parchean `_pulls`; aquí queda la original


def pulls(repo: str, expected: str) -> tuple[str, list[dict]]:
    """Envoltorio público de `_pulls`: las PR abiertas contra main."""
    return _pulls_real(repo, expected)


def _already_delivered(root: Path, token: str) -> bool:
    if any(token in message.text for message in inbox.messages(str(root), roles.po(str(root)))):
        return True
    for path in (root/'archivo').glob('*.md'):
        match = inbox.ARCHIVED.fullmatch(path.name)
        if match and match.group('pm') == roles.po(str(root)):
            if any(token in message.text for message in inbox.parse(path.read_text())):
                return True
    return False


def already_delivered(root: Path, token: str) -> bool:
    """Puerto público: ¿este token ya llegó al buzón del PO (vivo o archivado)?"""
    return _already_delivered(root, token)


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
                or base.get('ref') != refmain.NOMBRE or (base.get('repo') or {}).get('full_name') != name
                or head.get('ref') != delivery.get('pr_branch', branch)):
            raise ValueError('PR de cierre no corresponde a la entrega/repositorio')
        url = urlsplit(pr.get('html_url') or '')
        if url.scheme != 'https' or not url.netloc or url.path.rstrip('/') != f'/{name}/pull/{num}':
            raise ValueError('URL inválida del PR de cierre')
        validados.append(pr)
    if len(validados) > 1:
        raise ValueError('más de un PR de cierre para la misma entrega; requiere revisión')
    return validados


def _cerrar_por_chokepoint(root: Path, data: dict, pr: dict, sha: str) -> tuple[bool, str]:
    """Delega en dw.cierre.close: retira worktree/rama y persiste el estado."""
    from worktree import close as cierre
    request = data['id']
    try:
        cierre.close(str(root), request, sha, "", synchronize=True)
        return True, f"MERGED #{pr['number']} → cerrado por cierre.close {request}"
    except (ValueError, OSError, KeyError, TypeError, AttributeError, ImportError) as exc:
        return False, f"MERGED #{pr['number']} → cierre.close falló ({exc}); se conserva el aviso"


def _relevo_abierto(repo: str, name: str, pr: dict) -> dict | None:
    """Otra PR abierta con el MISMO head que `pr` (relevo), o None.

    El PM abre el relevo para re-registrar un head ya revisado tras cerrar la
    PR anterior. Un fallo de consulta no inventa relevo: se conserva la
    conducta de descartar y la pasada siguiente lo retoma.
    """
    head = (pr.get('head') or {}).get('sha')
    if (not isinstance(head, str) or not SHA.fullmatch(head)
            or not isinstance(name, str) or not name
            or not isinstance(repo, str) or not repo):
        return None
    try:
        _name, abiertas = _pulls(repo, name)
    except (OSError, ValueError, TypeError, AttributeError, KeyError):
        return None
    for otra in abiertas:
        if (otra.get('number') != pr.get('number')
                and (otra.get('head') or {}).get('sha') == head):
            return otra
    return None


def _descartar_por_chokepoint(root: Path, data: dict, pr: dict) -> tuple[bool, str]:
    """Delega en dw.cierre.descartar: mismo retiro y mismo motivo del cauce.

    RELEVO-PR-SIN-DESCARTE: si otra PR abierta comparte el head de esta PR
    cerrada sin merge, no se descarta: el pedido sigue `delivered`, su recibo
    apunta al relevo y el worktree no se retira.
    """
    from worktree import close as cierre
    relevo = _relevo_abierto(data.get("project", ""), data.get("pr_repo", ""), pr)
    if relevo is not None:
        from messaging.store import proyectar_recibo
        proyectar_recibo(str(root), data['id'], pr=relevo['number'],
                     pr_reemplazado=pr['number'])
        return True, (f"CLOSED #{pr['number']} sin merge → relevo #{relevo['number']} "
                      f"abierto con el mismo head; pedido sigue delivered")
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


def pedidos_vivos_por_linea(root: str, lector=None) -> dict[str, list[dict]]:
    """Única regla de vida: la une core.records con el predicado que inyectamos."""
    from core import records
    return records.pedidos_vivos_por_linea(
        root, predicado=lambda entry: vivo_para(estado_pedido(entry, root), cupo=True),
        lector=lector)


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
    import gate.queue as gate_cola, launcher.launch as lanzar  # el estado vigente lo da la cola; los pedidos, su único lector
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
    return turn.cita_para(repo, 'dev_worktree', 'cerrar', str(root), *objetivo,
                           '--integrado', sha, '--sincronizar')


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
                mid = ruteo.enviar(str(root), 'decision', 'pr-watch',
                    f"[encargo] PR listo para revisión: {pr['html_url']} — {pr['title']}. "
                    f"HEAD {sha}. Revisa checks y evidencia, prepara localhost y explica los cambios "
                    f"si es revisable en navegador. Este aviso no autoriza el merge. {token}")
                done.append(f"PR #{pr['number']} {sha}: PO avisado ({mid})")
                seen.add(token)
                escribir_estado(str(path), {'notified': sorted(seen)})
            return done
    except (OSError, ValueError, TypeError, AttributeError) as exc:
        return [f'PRs: consulta/aviso falló; se reintentará: {exc}']
