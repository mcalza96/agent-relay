#!/usr/bin/env python3
"""One mailbox per PM so they can tell each other what they need to know (references/inbox.md).
Each inbox/<PM>.md is one row per message; the last cell is `unread` until `ack`. `pending` is injected in
PM turns, `check` flags unread mail and runs the diagnostic; see --help for send/read/ack/hook/lanzar. Exit: 0
ok, 1 flagged, 2 usage error.
"""
from __future__ import annotations

from core import main as refmain, paths as _paths, reposo
from core.receipt_contract import argv_relay_puente
import argparse
import contextlib
import datetime
import json
import os
import re
import sys
import subprocess

import core.projects as proyectos, core.roles as roles, messaging.recipient as destino_valido  # AVISO-OBSOLETO-SE-CIERRA
from messaging import reposo_macos, unregistered  # CORTE-CAPAS-CORE / RELOJ-SIN-REPOSO R3: adaptador del sistema fuera del núcleo
from core.records import sesiones, FINAL, LANZAR_DIR, launch_records, line as leer_linea, recibos as leer_recibos  # CORTE-CAPAS-MAILBOX
from core.lecturas import alarma_servicio, items_nuevos, procesos_en_worktree  # CORTE-CAPAS-MAILBOX
import messaging.routing as ruteo
import core.thresholds as umbrales
import messaging.to_owner as al_dueno

try:
    import core.config as gestion  # type: ignore
except ImportError:
    gestion = None  # type: ignore

# ESTRUCTURA-CORTE-INBOX: una sola definición por primitiva; esta fachada
# reexporta la API pública sin que ningún llamador cambie.
from messaging.store import (  # noqa: E402
    Message, HEADER, NAME, ROW, CELL, FMT, AVISO_IMPERATIVOS, DECISION_RE,
    BLOQUEO_RE, SISTEMA, ETIQUETAS, ETIQUETA_RE, DESPIERTAN, INFORMATIVAS,
    despierta, aviso_no_respuesta, now, path_of, parse, messages, mailboxes,
    _aviso_imperativo, ARCHIVED, _archived_max, mailbox_arg, ensure_mailbox,
    pause, named_mailbox, _locked_update, send, ack, ack_propio,
    _linea_mensaje, read, gestion_de as _gestion_de, estado_celda as _estado)
from messaging.launch_queue import (  # noqa: E402
    pending, age_hours, _infer_expected, write_request, devs_procesados,
    status_recibo, pedido_abierto, _review_pending, read_dev_prompt, lanzar,
    sesiones_puerto, sesiones_puerto as _sesiones_puerto,
    turno_puerto, estado_puerto, estado_puerto as _estado_puerto, ms_de)
import messaging.launch_queue as launch_queue  # noqa: E402 -- seam: tests patch module attrs
import core.records as core_records  # noqa: E402 -- seam: tests patch launch_records
from core import lecturas as lecturas_mod  # noqa: E402 -- seam: tests patch procesos_en_worktree
from core import rust_puente  # noqa: E402


def _notice(carga: dict) -> dict:
    """Pure routing/authorization/identity decisions live in `relay notice` (RUST-31)."""
    return rust_puente.llamar("notice", carga)


# --- Identidad por registro (RUST-31): mudado desde `messaging.identity`
# (borrado). La decisión vive en `relay-avisos::identidad::desde_sesion`;
# aquí solo se juntan los reclamos (env, título, última lectura) como antes.
def plain(name: str) -> str:
    """`PM-auditoría` y `PM-auditoria` son el mismo buzón: los prompts traen tilde, los archivos no."""
    return str(_notice({"op": "identidad.plain", "nombre": name or ""})["plano"])


def destinatario_de(prompt: str) -> str | None:
    """Identidad explícita en el primer prompt: TO: <buzón> o Eres PM-<línea>."""
    return _notice({"op": "identidad.destinatario", "prompt": prompt or ""}).get("buzon")


def commands(data: str) -> list[str]:
    """Los comandos shell que corrió un mensaje guardado: solo la entrada, nunca la salida."""
    try:
        content = json.loads(data).get("content") or []
    except (ValueError, AttributeError):
        return []
    found = []
    for c in content if isinstance(content, list) else []:
        cmd = ((c.get("state") or {}).get("input") or {}).get("command") if isinstance(c, dict) else None
        if isinstance(cmd, str):
            found.append(cmd)
    return found


def texto_usuario(fila) -> str:
    """El texto que la persona escribió, en la forma neutral que entrega el puerto."""
    try:
        datos = json.loads(fila[0]) if fila else {}
    except (ValueError, TypeError):
        return fila[0] if fila else ""
    if not isinstance(datos, dict):
        return ""
    partes = datos.get("content") if isinstance(datos.get("content"), list) else []
    return datos.get("text") or "".join(c.get("text", "") for c in partes if isinstance(c, dict))


def firmantes_de(turno: dict) -> set[str]:
    """Nombres con que la sesión firma sus envíos, según lo que el puerto observó."""
    firma = re.compile(r"inbox\.py\s+send\b[^\n;&|]*?--from[=\s]+[\"']?([\w.-]+)")
    out = set()
    for valor in (turno.get("firmantes") or []):
        if "--from" in valor:
            out.update(plain(n) for n in firma.findall(valor))
        else:
            out.add(plain(valor))
    return out


_TITULO_PM = re.compile(r"^\s*(PO|PM-[\w.-]+)")


def _titulo_sesion(root: str, sesion: str, db_path: str | None = None) -> str | None:
    """El buzón que la sesión reclama por su título, o None.

    Solo cuenta si nombra un buzón gestionado (`PM-*`, `PO`).
    """
    titulo = None
    for s in sesiones_puerto(root):
        if s.get("id") == sesion:
            titulo = s.get("titulo")
            break
    if not titulo:
        return None
    m = _TITULO_PM.match(str(titulo))
    if not m:
        return None
    buzon = plain(m.group(1))
    return buzon if roles.es_buzon_gestionado(buzon) else None


_READ = re.compile(r"inbox\.py\s+read\s+(?P<root>\"[^\"]+\"|'[^']+'|\S+)\s+(?P<pm>[\w.-]+)(?![\w.-])")


def _buzon_por_sesion(root: str, sesion: str, db_path: str | None = None) -> tuple[str | None, bool]:
    """(último buzón propio leído, identidad conocida) desde `ultimo_turno` del
    puerto; una lectura de revisión no cuenta si hay identidad. Sin puerto,
    (None, False)."""
    sesion = (sesion or "").strip()
    if not sesion:
        return None, False
    turno = turno_puerto(root, sesion)
    if not turno:
        return None, False
    a = destinatario_de(turno.get("primer_prompt") or turno.get("prompt") or "")
    permitidos = ({a} if a else set()) | firmantes_de(turno)
    real = os.path.realpath(root)
    cajas = set(mailboxes(root))
    cwd = turno.get("directorio") or ""
    for s in sesiones_puerto(root):
        if s.get("id") == sesion and s.get("directorio"):
            cwd = s["directorio"]
            break
    for cmd in reversed(turno.get("shell") or []):
        if not isinstance(cmd, str):
            continue
        m = _READ.search(cmd)
        if not m:
            continue
        pm = plain(m.group("pm"))
        if pm not in cajas:
            continue
        if permitidos and pm not in permitidos:
            continue  # leyó un buzón ajeno para revisarlo: no es el suyo
        path = os.path.join(cwd or "", os.path.expanduser(m.group("root").strip("'\"")))
        if real == os.path.realpath(path):
            return pm, bool(permitidos)
        named = named_mailbox(path)
        if named and real == os.path.realpath(named):
            return pm, bool(permitidos)
    return None, bool(permitidos)


def _reclamos(root: str, sesion: str) -> list[str]:
    """Reclamos normalizados de buzón (env, título, última lectura)."""
    reclamos: list[str] = []
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env and roles.es_buzon_gestionado(plain(env)):
        reclamos.append(plain(env))
    try:
        titulo = _titulo_sesion(root, sesion)
    except Exception:
        titulo = None
    if titulo and titulo not in reclamos:
        reclamos.append(titulo)
    try:
        leido, _ = _buzon_por_sesion(root, sesion)
    except Exception:
        leido = None
    if leido and roles.es_buzon_gestionado(plain(leido)) and plain(leido) not in reclamos:
        reclamos.append(plain(leido))
    return reclamos


def relevo_estado(root: str, sesion: str, db_path: str | None = None) -> tuple[str, str | None, str | None]:
    """(estado, buzon, vigente): `vigente`, `relevada` o `ajena`.

    El registro decide (RUST-31); el reclamo sale del env, el título o la
    última lectura. Sin base o con falla, `ajena`."""
    sesion = (sesion or "").strip()
    if not sesion:
        return ("ajena", None, None)
    try:
        records = sesiones(root)
    except Exception:
        return ("ajena", None, None)
    salida = _notice({"op": "identidad.desde_sesion", "sesion": sesion,
                      "reclamos": _reclamos(root, sesion), "registro": records})
    estado = salida.get("estado")
    if estado == "vigente":
        return ("vigente", salida.get("buzon"), salida.get("sesion"))
    if estado == "relevada":
        return ("relevada", salida.get("buzon"), salida.get("vigente"))
    return ("ajena", None, None)


def buzon_propio(root: str, titulo: str | None = None, sesion: str | None = None,
                 db_path: str | None = None) -> str | None:
    """Buzón propio: AGENT_RELAY_BUZON o el título exacto; con identidad conocida
    el candidato debe estar entre destinatarios/firmantes, sin ella la última
    lectura y luego el título."""
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env:
        return env
    records = sesiones(root) if sesion else None
    if records is not None:
        for pm, entry in records.items():
            if entry["id"] == sesion and not entry.get("creating"):
                return pm
    if sesion:
        try:
            cand, con_identidad = _buzon_por_sesion(root, sesion, db_path)
        except Exception:
            cand, con_identidad = None, False
        if cand:
            return None if records is not None and roles.es_buzon_gestionado(cand) else cand
        if con_identidad:
            return None
    titulo = (titulo or "").strip()
    if records is not None and roles.es_buzon_gestionado(plain(titulo)):
        return None
    return titulo if titulo in mailboxes(root) else None


def identidad(cwd: str, sesion: str | None = None) -> tuple[str, str | None]:
    """(carpeta de buzones, buzón propio) de una sesión que vive en `cwd`.

    IDENTIDAD-POR-REGISTRO: el único punto que lo resuelve (`relay quien`, el
    hook y el plugin lo usan). Sin gestión es un ValueError, nunca una ruta inventada.
    """
    r = subprocess.run(["git", "rev-parse", "--show-toplevel"], cwd=cwd,
                       capture_output=True, text=True)
    top = r.stdout.strip()
    if r.returncode != 0 or not top or gestion is None:
        raise ValueError(f"{cwd} no está en un repositorio con gestión")
    root = os.path.abspath(gestion.inbox_root(top))
    if not os.path.isdir(root):
        raise ValueError(f"no existe la carpeta de buzones {root}")
    return root, buzon_propio(root, sesion=sesion)


# --- Autorización tipada (RUST-31): mudado desde `messaging.authorization`
# (borrado). La validación y el destino los decide `relay notice`; el envío
# y el barrido siguen aquí, junto al buzón.
def _pedir_destino(root: str, tipo: str, reemplazos=()) -> str | None:
    """Buzón que tiene `autoriza:<tipo>`, o None (fail-closed → al-dueño)."""
    salida = _notice({"op": "autorizacion.destino", "tipo": tipo,
                      "reemplazos": list(reemplazos),
                      "buzones": roles.roles_con_autoriza(f"autoriza:{tipo}", root)})
    return salida.get("destino")


def pedir(root: str, tipo: str, ticket: str | None, motivo: str,
          sender: str, head: str | None = None, reemplazos=()) -> str | None:
    """Valida, resuelve el destino y envía una autorización por `ruteo.enviar`."""
    salida = _notice({"op": "autorizacion.validar", "tipo": tipo,
                      "ticket": ticket, "motivo": motivo})
    if "denegado" in salida:
        raise ValueError(salida["denegado"])
    tipo, ticket, motivo = salida["tipo"], salida["ticket"], salida["motivo"]
    if tipo == "files":
        rutas = _notice({"op": "autorizacion.rutas", "motivo": motivo})["rutas"]
        motivo = f"{motivo} · rutas: {'; '.join(rutas)}"
    fija = (f"autorizacion tipo={tipo} ticket={ticket} head={head or '-'} "
            f"PM={sender} motivo={motivo}")
    dest = _pedir_destino(root, tipo, reemplazos)
    if dest is None:
        texto = f"[al-dueño] {fija}"
        if tipo == "candados-ok" and not reemplazos:
            texto += " (sin reemplazo por assert borrado)"
        if tipo == "tope":
            texto += (" (pide mover la lógica a un módulo nuevo o agregar el archivo "
                      "nuevo a Files; no se sube el tope de frontera.txt)")
        return ruteo.enviar(root, "al-dueno", sender, texto, ticket=ticket)
    return ruteo.enviar(root, "autorizacion", sender, f"[encargo] {fija}",
                        ticket=ticket, pm=dest)
from messaging.store import (  # noqa: E402
    abrir_estado, crear_dir_estado, mover_estado, borrar_estado)
import glob as _glob  # noqa: E402 -- `_lineas_abiertas` (RUST-32) lista `.lineas/*.json`
from board.launchable import (_archivos_ticket, _deps_fila, _entregas_abiertas,
                       _lanzables_y_oportunidades_datos, _linea_ticket,
                       exigir_sesion_pm, lanzables)  # noqa: E402
from worktree.freeze import exigir_descongelado  # noqa: E402
from messaging.store import launch_lock_unico as launch_lock  # noqa: E402,E501
from worktree.lines import quieto_en_linea  # noqa: E402

# M-2381/M-2354: `inbox` es la fachada; los lectores ajenos usan estos puertos.
# RUST-32: lecturas mudadas desde `messaging.opportunities` y `messaging.watch`
# (borrados). Los avisos viven en `relay avisos pasar`; aquí solo quedan las
# lecturas que usan el tablero, las vistas y el despertar. Sin lógica nueva.
OPO_TERMINAL = ("closed", "dropped", "descartado", "fusionado")

ESTADO_CHECK = ".check-estado.json"  # registro de enviados (sin duplicar nivel)
TICKET_RE = re.compile(r"([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)")


def _linea_en_main(project: str, branch: str, base: str | None) -> str | None:
    """SHA de main si el head ya está ahí; None si activo, '' si la rama no existe."""
    if not project or not branch:
        return None
    try:
        rama = subprocess.run(["git", "-C", project, "rev-parse", "--verify", branch],
                              capture_output=True, text=True)
        if rama.returncode:
            return ""  # rama retirada: no está activa, aunque quede el registro
        head = rama.stdout.strip()
        if not head:
            return ""
        if base and head == base:
            return None  # recién abierta: activa sin commits propios
        sha_main = refmain.sha(project)
        if not sha_main:
            return None
        viejo = subprocess.run(["git", "-C", project, "merge-base",
                                "--is-ancestor", head, sha_main], capture_output=True)
        return sha_main if viejo.returncode == 0 else None
    except Exception:
        return None


def _linea_activa(ln: dict) -> bool:
    """Único predicado: `_linea_en_main` es None ⇒ activa (o duda, fail-closed)."""
    return _linea_en_main(ln.get("project") or "", ln.get("branch") or "",
                          ln.get("base")) is None


def linea_activa(ln: dict) -> bool:
    """Entrada pública del predicado para otros módulos (sin tocar su privado)."""
    return _linea_activa(ln)


def _lineas_abiertas(root: str) -> list[dict]:
    """Líneas activas de `.lineas/*.json`, según su rama contra origin/main."""
    try:
        rutas = sorted(_glob.glob(os.path.join(root, ".lineas", "*.json")))
    except OSError:
        return []
    lineas = []
    for path in rutas:
        try:
            with open(path, encoding="utf-8") as f:
                datos = json.load(f)
        except (OSError, ValueError):
            continue
        if isinstance(datos, dict) and datos.get("branch") and _linea_activa(datos):
            lineas.append(datos)
    return lineas


def _minutos(texto: str, today: datetime.datetime) -> float | None:
    """Minutos entre `today` y Updated (FMT); sin hora, fail-closed."""
    try:
        momento = datetime.datetime.strptime(texto.strip(), FMT)
    except ValueError:
        m = re.match(r"(\d{4}-\d{2}-\d{2})", (texto or "").strip())
        if not m:
            return None
        try:
            dia = datetime.datetime.strptime(m.group(1), "%Y-%m-%d").date()
        except ValueError:
            return None
        if dia >= today.date():  # hoy (o futuro): sin hora no se sabe la edad
            return None
        momento = datetime.datetime.combine(dia, datetime.time(23, 59),
                                            tzinfo=today.tzinfo)
    return reposo.minutos_despierto(momento, today)


def edad_fila(celdas: list[str], today: datetime.datetime) -> float | None:
    """Minutos desde Updated (o la fecha en State) de la fila, o None."""
    actual = celdas[6].strip() if len(celdas) > 6 else ""
    minutos = _minutos(actual, today) if actual else None
    if minutos is None:
        m = re.search(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2} [+-]\d{4}", _estado(celdas))
        minutos = _minutos(m.group(0), today) if m else None
    return minutos


def _orden_drop(gestion: str, t: str) -> str:
    return f"python3 scripts/relay.py status marcar {gestion} {t} dropped --nota <porque>"


def _visto_tecnico(reg: dict) -> bool:
    """Visto del técnico: clave neutral, con la histórica como reserva de lectura."""
    return bool(reg.get("tecnica", reg.get(roles.BUZON_TECNICO_HISTORICO, False)))


def _previo_vigilancia(estado: dict) -> dict:
    """Vigilancia previa: único punto para el cálculo de oportunidades."""
    return {t: (bool(r.get("po")), _visto_tecnico(r))
            for t, r in ((estado.get("vigilancia") or {}).items())
            if isinstance(r, dict)}


def corte_arranque(estado: dict, today: datetime.datetime) -> datetime.datetime:
    """Corte = primera corrida guardada en el estado; sin estado, la fija hoy."""
    raw = estado.get("corte_arranque") if isinstance(estado, dict) else None
    if isinstance(raw, str):
        try:
            return datetime.datetime.strptime(raw, FMT)
        except ValueError:
            pass
    estado["corte_arranque"] = today.strftime(FMT)
    return today


_corte_arranque = corte_arranque


def _desde_corte(m: Message, corte: datetime.datetime) -> bool:
    """R5 (fix 1): el mensaje cuenta si es posterior al corte de arranque
    (momento de la primera corrida, en estado). Fecha ilegible: cuenta (no
    se pierde un pendiente por un formato malo)."""
    try:
        return datetime.datetime.strptime(m.sent, FMT) >= corte
    except ValueError:
        return True


def _posterior(pm2: str, m2: Message, pm: str, m: Message,
               orden: dict[tuple[str, str], int]) -> bool:
    """M-629 (R4 fix 1): mismo buzón manda el orden de fila; entre buzones,
    la fecha (el PO responde en el buzón del PM, que se enumera primero)."""
    o1, o2 = orden[(pm, m.id)], orden[(pm2, m2.id)]
    if o2 != o1:
        if o2 > o1:
            return True
        try:
            t1 = datetime.datetime.strptime(m.sent, FMT)
            t2 = datetime.datetime.strptime(m2.sent, FMT)
        except ValueError:
            return False
        return t2 >= t1
    return False


def _fecha_estricta(m2: Message, m: Message) -> bool:
    try:
        return datetime.datetime.strptime(m2.sent, FMT) > datetime.datetime.strptime(m.sent, FMT)
    except ValueError:
        return False


_CACHE_DECISIONES: dict = {}


def decisiones_pendientes(root: str, corte: datetime.datetime) -> list[tuple[str, Message]]:
    """Pendientes que exigen acción sin salida observable (OBLIGACION-ABIERTA, R2-R5)."""
    todas: list[tuple[str, Message]] = [(pm, m) for pm in mailboxes(root)
                                        for m in messages(root, pm)]
    cerrados = al_dueno.recibos_cerrados(root)
    clave = (os.path.abspath(root), corte, tuple((pm, m.id, m.text, m.unread) for pm, m in todas), tuple(sorted(cerrados)))
    if clave in _CACHE_DECISIONES:
        return _CACHE_DECISIONES[clave]
    orden = {(pm, m.id): i for i, (pm, m) in enumerate(todas)}
    citas: dict[str, list[tuple[str, Message]]] = {}
    for pm2, m2 in todas:
        for cid in re.findall(r"\bM-\d+\b", m2.text):
            citas.setdefault(cid, []).append((pm2, m2))
    mergeadas = al_dueno.prs_mergeadas(root)
    exigentes = [(pm, m) for pm, m in todas
                 if al_dueno.exigente(m, root, pm, mergeadas, cerrados) and _desde_corte(m, corte)]
    pendientes = []
    for pm, m in exigentes:
        pat = re.compile(r"\b" + re.escape(pm) + r"\s+" + re.escape(m.id) + r"\b")
        if not any((pm2, m2) != (pm, m)
                   and (pat.search(m2.text) or pm2 in (pm, m.sender)) and (
                       re.match(r"\[respuesta\](?:\s|$)", m2.text, re.I)
                       and (orden[(pm2, m2.id)] > orden[(pm, m.id)] if pm2 == pm
                            else _fecha_estricta(m2, m))
                       or m2.sender not in SISTEMA
                       and _posterior(pm2, m2, pm, m, orden))
                   for pm2, m2 in citas.get(m.id, ())):
            pendientes.append((pm, m))
    if len(_CACHE_DECISIONES) > 8: _CACHE_DECISIONES.clear()
    _CACHE_DECISIONES[clave] = pendientes
    return pendientes


_decisiones_pendientes = decisiones_pendientes


def _empieza(estado: str, *prefs: str) -> bool:
    e = estado.strip().lower()
    return any(e.startswith(p) for p in prefs)


def _cargar_estado(root: str) -> dict:
    try:
        with open(os.path.join(root, ESTADO_CHECK), encoding="utf-8") as f:
            datos = json.load(f)
            return datos if isinstance(datos, dict) else {}
    except (OSError, ValueError):
        return {}


def _filas_status(gestion: str, lector=None) -> list[tuple[str, str, list[str]]]:
    """[(epica, ticket, celdas)]; en el fondo vale la celda que él escribió.

    `lector` es el memo del refresco: se lo pasa a la derivación para que el
    predicado de vida no vuelva a abrir las mismas fuentes por cada fila.
    """
    import board.status as status  # noqa: E402  (perezoso: se importan entre sí)
    salida = []
    with status.con_ascendientes():  # un solo `gh pr list` por llamada, no por fila
        for ruta, _, celdas in status.filas(gestion):
            if celdas[0].strip().lower() == "ticket":
                continue
            m = TICKET_RE.match(celdas[0].strip())
            if not m: continue
            e = status.estado_de(celdas[3])
            if not status.en_fondo() and e in status.DERIVADOS:
                celdas = list(celdas); celdas[3] = status.estado_derivado(m.group(1), gestion, celda=celdas[3], lector=lector) + celdas[3][len(e):]
            salida.append((os.path.basename(os.path.dirname(ruta)), m.group(1), celdas))
    return salida


# M-2354: `inbox` es la fachada; los lectores ajenos usan este puerto público.
def filas_status(gestion: str, lector=None) -> list[tuple[str, str, list[str]]]:
    """Filas del tablero ya derivadas, sin exponer el nombre privado."""
    return _filas_status(gestion, lector)


def _lineas_wakes(root: str, corte: datetime.datetime | None = None) -> list[tuple[str, str, bool, list[str]]]:
    """(cruda, pm, woke, ids) de `.wakes.log`; con corte, solo lee el final."""
    try:
        with open(os.path.join(root, ".wakes.log"), "rb") as f:
            if corte is None:
                crudas = f.read().decode("utf-8", "replace").splitlines()
            else:
                pref, tam = corte.strftime("%Y-%m-%d %H:%M"), os.fstat(f.fileno()).st_size
                f.seek(max(0, tam - 65536))
                crudas = f.read().decode("utf-8", "replace").splitlines()
                crudas = crudas[1:] if tam > 65536 else crudas
                crudas = [r for r in crudas if not (r[:4].isdigit() and r[:16] < pref)]
    except OSError:
        return []
    out = []
    for raw in crudas:
        p = raw.split()
        if len(p) >= 4:
            woke = len(p) >= 8 and p[4] == "woke" and p[6] == "for"
            out.append((raw, p[3], woke, p[7:] if woke else []))
    return out


def _sesion_registrada(root: str, pm: str) -> str | None:
    """Id de sesión del buzón en el registro (cualquier harness), o None.

    Sin registro es «sin sesión», no atasco: mide actividad, no vigencia.
    """
    try:
        entrada = sesiones(root).get(pm)
    except Exception:
        return None
    if isinstance(entrada, str):
        return entrada or None
    if isinstance(entrada, dict) and not entrada.get("creating"):
        return entrada.get("id") or None
    return None


def _conteo_wakes(root: str, pm: str, ids: list[str],
                  corte: datetime.datetime | None = None,
                  lineas: list | None = None) -> dict[str, int]:
    """Wakes que nombran ese id para ese buzón sin ack (M-598); `lineas` evita releer.

    BARRIDO-MAQUINA-LENTO: antes se recorría TODO `.wakes.log` por cada id
    (90 buzones × no-leídos × 36 MB). Un solo recorrido cuenta los ids de cada
    línea `woke` y devuelve los pedidos; el resultado es idéntico (un id
    repetido dentro de una línea cuenta una vez, como `mid in wids`).
    """
    lineas = lineas if lineas is not None else _lineas_wakes(root, corte)
    conteos: dict[str, int] = {}
    for _, p, woke, wids in lineas:
        if woke and p == pm:
            for mid in set(wids):
                conteos[mid] = conteos.get(mid, 0) + 1
    return {mid: conteos.get(mid, 0) for mid in ids}


def _tope_reenvios(root: str) -> float:
    """Tope M-598 desde UMBRALES-UNICO (R4 fix 4): reenvios sin ack antes del
    resumen + ATASCO con sesion activa."""
    return umbrales.leer(root)["dp_tope_reenvios"]


def resumen_wake(root: str, pm: str) -> str | None:
    """Resumen del wake al superar el tope de reenvíos (M-598), o la instrucción
    ASISTENTE-DUENO si el buzón del asistente tiene [al-dueño] sin leer. None si
    no hay nada (el wake entrega el cuerpo normal)."""
    noleidos = [m for m in messages(root, pm) if m.unread]
    if not noleidos:
        return None
    partes = []
    instr = al_dueno.instruccion(root, pm, noleidos)
    if instr:
        partes.append(instr)
    if any(n > _tope_reenvios(root) for n in
           _conteo_wakes(root, pm, [m.id for m in noleidos]).values()):  # M-598
        ids = ", ".join(m.id for m in noleidos)
        partes.append(f"tienes {len(noleidos)} pendientes: {ids}, haz ack")
    return " ".join(partes) if partes else None


def aviso_wake(root: str, pm: str, sid: str | None):
    """Constructor único del aviso (implementado en `despertar.py`, su núcleo)."""
    import wakeup.wake as despertar  # diferido: despertar importa inbox
    return despertar.aviso_wake(root, pm, sid)


def _dev_buzon_vivo(root: str, buzon: str) -> bool:
    """Pedido vigente con sesión activa para este buzón, según `sesiones`/`estado` del puerto."""
    import board.archive as archivar  # primitiva de archivado existente
    try:
        if os.path.getsize(os.path.join(root, ".wakes.log")) > 256 * 1024:  # como `tick.log`
            archivar.wakes(root, datetime.datetime.now().astimezone(), False)
    except OSError:
        pass
    terminales = FINAL | {"finished", "verified"}  # legados sin recibo real
    procesados = launch_queue.devs_procesados(root)
    sesiones = launch_queue.sesiones_puerto(root)
    for pedido in core_records.launch_records(root):
        sid = pedido.get("session")
        if not sid or sid in procesados or pedido.get("status") in terminales:
            continue
        if launch_queue.estado_puerto(root, sid) != "ocupada":
            continue
        s = next((s for s in sesiones if s.get("id") == sid), {})
        destino = s.get("buzon")
        if destino in (None, "dev") and pedido.get("ticket"):
            destino = f"dev-{pedido['ticket']}"
        if destino != buzon:
            continue
        if pedido.get("id") and launch_queue.status_recibo(root, pedido["id"]) in terminales:
            continue
        return True
    return False


def _devs_corriendo(root: str, db=None) -> dict:
    """pm -> [tickets] con dev vivo: puerto ocupado o proceso en su worktree.

    LINEA-QUIETA-DEV-VIVO: `inactiva` con el `run` vivo; la vida sale de `wake_nucleo`.
    """
    corriendo: dict = {}
    try:
        registros = core_records.launch_records(root)
    except Exception:
        return corriendo
    for e in registros:
        sid = e.get("session")
        directorio = e.get("directory")
        if sid and (launch_queue.estado_puerto(root, sid) == "ocupada"
                    or (directorio and os.path.isdir(directorio)
                        and lecturas_mod.procesos_en_worktree(directorio))):
            corriendo.setdefault(e.get("pm") or "?", []).append(e.get("ticket") or "?")
    return corriendo


def _pms_libres(root: str, db) -> list[str]:
    """PMs that can launch: no per-PM cap (CUPO-REAL); only MAX_GLOBAL.

    Neither an open PR nor a running dev occupies: the line freezes, not the work.
    """
    return sorted(pm for pm in mailboxes(root)
                  if pm != roles.po(root) and roles.es_buzon_gestionado(pm))


def _despertar_falla(ultimo: str | None) -> bool:
    """The last `.wakes.log` line for the mailbox is a wake that did not deliver."""
    p = (ultimo or "").split()
    return p[4:6] == ["wake", "failed"] or p[4:5] in (["skipped:"], ["busy:"])


def _min_desde(enviado: str, today: datetime.datetime) -> float:
    """Minutes since the `YYYY-MM-DD HH:MM -0300` stamp of a message; 0 when unreadable."""
    try:
        t = datetime.datetime.strptime(enviado.strip(), "%Y-%m-%d %H:%M %z")
    except ValueError:
        return 0.0
    return reposo.minutos_despierto(t, today)


devs_corriendo = _devs_corriendo  # pública: `sweep` la llama sin nombre privado


def _cupo_ocioso(root: str, gestion: str, today: datetime.datetime, estado: dict,
                 lanz: list[dict], filas: list[tuple[str, str, list[str]]]
                 ) -> tuple[list[str], str, str]:
    """Sección de cupo del aviso único (`motivo` None, quietud > umbral): calcula
    la firma estable de tickets; el aviso (`_oportunidades`) lo envía a cada PM
    con `hecho="oportunidad"` y `head="ocioso"`, no en un `[oportunidades]`."""
    u = umbrales.leer(root)
    celdas_por_ticket = {t: c for _, t, c in filas}
    quietos = []
    for item in lanz:
        if item["motivo"] is not None:
            continue
        celdas = celdas_por_ticket.get(item["ticket"])
        mins = edad_fila(celdas, today) if celdas else None
        if mins is not None and mins > u["cupo_ocioso_min"]:
            quietos.append((item, mins))
    vistos = estado.setdefault("cupo_ocioso", {})
    if not isinstance(vistos, dict):
        vistos = estado["cupo_ocioso"] = {}
    if not quietos:
        vistos.pop("firma", None)
        return [f"cupo ocioso: ninguno > {u['cupo_ocioso_min']} min"], "", ""
    firma = "|".join(item["ticket"] for item, _ in quietos)
    detalle = " · ".join(
        f"{item['ticket']} (PM {item['pm']}, {', '.join(item['files'])}) quieto {mins:.0f} min"
        for item, mins in quietos)
    vistos["firma"] = firma
    return ([f"cupo ocioso: {len(quietos)} lanzables quietos > {u['cupo_ocioso_min']} min: "
             + ", ".join(item["ticket"] for item, _ in quietos)], detalle, firma)


def _pasar_avisos(root: str) -> tuple[list[str], list[str]]:
    """One drain pass through the binary (`relay avisos pasar`); best-effort,
    so a missing binary or a red pass never breaks the caller."""
    try:
        proc = subprocess.run(argv_relay_puente("avisos", "pasar", "--inbox", root),
                              capture_output=True, text=True, timeout=120)
    except Exception as exc:
        return [f"avisos: sin pasar ({exc})"], []
    lineas = [l for l in proc.stdout.splitlines() if l.strip()]
    if proc.returncode != 0:
        detalle = proc.stderr.strip().splitlines()
        cola = f": {detalle[-1]}" if detalle else ""
        lineas.append(f"avisos: sin pasar (rc={proc.returncode}{cola})")
    return lineas, []


def _guardar_estado(root: str, estado: dict) -> None:
    """Persist the check state; best-effort, never breaks the diagnostic."""
    try:
        launch_queue.write_request(os.path.join(root, ESTADO_CHECK), estado)
    except Exception:
        pass


def diagnostico(root: str, today: datetime.datetime | None = None,
                db_path: str | None = None) -> tuple[list[str], list[str]]:
    """RUST-32: notices drain from the transition log now, plus due obligation
    escalation (blocking pending) until the motor owns mailbox obligations."""
    today = today or datetime.datetime.now().astimezone()
    lineas, flags = _pasar_avisos(root)
    try:
        import messaging.resuelto as resuelto
        estado = _cargar_estado(root)
        corte = _corte_arranque(estado, today)
        memo: dict = {}
        pendientes, _ = resuelto.revisar(root, _decisiones_pendientes(root, corte), memo=memo)
        asis = al_dueno.asistente(root)
        le, fe = al_dueno.escala(root, pendientes, today, asis, memo=memo)
        lineas.extend(le)
        flags.extend(fe)
        la, fa = al_dueno.alarma(root, corte, today, asis, memo=memo)
        lineas.extend(la)
        flags.extend(fa)
        try:
            import board.launchable as _lanzables_mod
            gestion = _gestion_de(root)
            if gestion:
                for _item in _lanzables_mod.lanzables(gestion):
                    if _item.get("motivo") is None:
                        lineas.append(f"lanzable: {_item['ticket']} ({', '.join(_item.get('files', []))})")
        except Exception:
            pass
        _guardar_estado(root, estado)
    except Exception:
        pass
    return lineas, flags


def check(root: str, max_hours: float, today: datetime.datetime | None = None) -> list[str]:
    today = today or datetime.datetime.now().astimezone()
    flags = []
    with contextlib.suppress(Exception):  # DESPERTAR-PENDIENTE: best-effort, nunca rompe el check
        import wakeup.wake as despertar
        despertar.retomar_pendientes(root)
    for pm in mailboxes(root):
        seen = set()
        vivos = messages(root, pm)
        entregados = _conteo_wakes(root, pm, [m.id for m in vivos], lineas=_lineas_wakes(root))
        for m in vivos:
            if m.id in seen:
                flags.append(f"{pm}: {m.id} repeats")
            seen.add(m.id)
            if not m.unread:
                continue
            age = age_hours(m.sent, today)
            if age is None:
                flags.append(f"{pm}: {m.id} has an unreadable date {m.sent!r}")
            elif age > max_hours:
                estado = "entregado sin ack hace" if entregados[m.id] else "unread for"
                flags.append(f"{pm}: {m.id} from {m.sender} {estado} {age:.0f} h")
    flags.extend(unregistered.sin_registro(root, today))
    flags.extend(alarma_servicio())
    return flags


def _kick(root: str) -> None:
    """EJEC-P3: dispara el barrido desde check/lanzar, sin Programador de tareas (D-15)."""
    if not any(e.get("project") for e in launch_records(root)):
        return  # sin repo conocido, nada que barrer
    # El barrido es del núcleo: no depende de qué harness esté usando el buzón.
    # Arranca por nombre de comando, igual antes y después del retiro del puente.
    subprocess.Popen(argv_relay_puente("barrido", "--kick", root),
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL, start_new_session=(os.name == "posix"))


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("send", help="write a message to another PM's mailbox")
    s.add_argument("root")
    s.add_argument("--to", required=False)
    s.add_argument("--from", dest="sender", required=True)
    s.add_argument("text", nargs="?")
    s.add_argument("--msg", default=None,
                   help="alias del texto posicional (error si viene con texto o sin texto)")
    s.add_argument("--pide", default=None, help="tipo de autorización; resuelve el destino")
    s.add_argument("--ticket", default=None)
    s.add_argument("--head", default=None)
    s.add_argument("--reemplazo", action="append", default=[])
    r = sub.add_parser("read", help="print a PM's unread messages")
    r.add_argument("root")
    r.add_argument("pm")
    r.add_argument("--todos", action="store_true",
                   help="imprime también las leídas del archivo vivo (no el archivado)")
    a = sub.add_parser("ack", help="mark messages read, after acting on them")
    a.add_argument("root")
    a.add_argument("pm")
    a.add_argument("ids", nargs="+")
    a.add_argument("--sesion", default=None, help="id de sesión: identidad contra .pm-sessions.json")
    p = sub.add_parser("pending", help="la línea del buzón propio con no leídos, o nada")
    p.add_argument("root")
    p.add_argument("--titulo", "--buzon", dest="titulo", default=None,
                   help="título de la sesión (el buzón solo si lo nombra exacto)")
    p.add_argument("--sesion", default=None,
                   help="id de sesión (el último buzón que esa sesión leyó)")
    rl = sub.add_parser("relevada", help="si una sesión PM/PO fue reemplazada: vigente, relevada o ajena")
    rl.add_argument("root")
    rl.add_argument("--sesion", required=True, help="id de sesión a evaluar")
    rl.add_argument("--db", default=None, help="base del harness (por defecto, la del servicio)")
    c = sub.add_parser("check", help="flag messages unread for too long")
    c.add_argument("root")
    c.add_argument("--max-hours", type=float, default=4)
    c.add_argument("--sin-barrido", action="store_true",
                   help="no dispara el barrido (lo usa `barrido.py`)")
    h = sub.add_parser("hook", help="for a harness hook: prints `pending`, never fails")
    h.add_argument("root", nargs="?", default=None,
                   help="carpeta de buzones; sin ella se resuelve desde el cwd")
    g = sub.add_parser("registrar", help="da de alta la sesion de este buzon en su harness")
    g.add_argument("root")
    g.add_argument("buzon")
    g.add_argument("--harness", required=True,
                   help="nombre del adapter; el harness del servicio usa su alta propia --pm")
    g.add_argument("--sesion", required=True, help="id de sesion en ese harness")
    lz = sub.add_parser("lanzar", help="encola un dev para el lanzador del servicio")
    lz.add_argument("root")
    lz.add_argument("--pm", required=True, help="PM dueño, ej. PM-ui")
    lz.add_argument("--ticket", required=True, help="id del ticket, ej. CAL-25")
    lz.add_argument("--prompt", required=True, help="ruta al prompt del dev")
    lz.add_argument("--from", dest="sender", default=None, help="quien pide el lanzamiento (por defecto, el PM)")
    lz.add_argument("--repo", dest="project", help="repositorio de aplicación (por defecto, repo del directorio actual)")
    lz.add_argument("--linea", help="rama pm/<línea>; por defecto, la línea abierta del PM (se abre si no tiene)")
    lz.add_argument("--harness", help="nombre del adapter; por defecto, el del servicio")
    lz.add_argument("--retry", action="store_true", help="devolución explícita del PM tras revisar una entrega; no salta pedidos activos o inciertos")
    args = ap.parse_args(argv)

    try:
        if args.cmd not in ("lanzar", "hook"):  # lanzar has its own check; a hook never fails
            args.root = mailbox_arg(args.root, create=args.cmd == "send")
        if args.cmd == "lanzar":
            print(lanzar(args.root, args.pm, args.ticket, args.prompt, args.sender, retry=args.retry, project=args.project, linea=args.linea, harness=args.harness))
            proyectos.suelto("lanzar", args.root)  # FONDO-A-EVENTOS: el tick corre ya
            return 0
        elif args.cmd == "send":
            if (args.msg is None) == (args.text is None):
                raise ValueError("send necesita el texto posicional o --msg, no ambos ni ninguno")
            if args.pide:
                print(pedir(args.root, args.pide, args.ticket,
                            args.msg if args.msg is not None else args.text,
                            args.sender, args.head, args.reemplazo))
                return 0
            if not args.to:
                raise ValueError("send necesita --to (o --pide)")
            destino_valido.validar_cli(args.root, args.to)
            print(send(args.root, args.to, args.sender,
                       args.msg if args.msg is not None else args.text))
        elif args.cmd == "read":
            print(read(args.root, args.pm, todos=args.todos))
        elif args.cmd == "ack":
            missing = ack_propio(args.root, args.pm, args.ids, sesion=args.sesion)
            if missing:
                print(f"not found: {' '.join(missing)}", file=sys.stderr)
                return 2
            print("ok")
        elif args.cmd == "check":
            reposo_macos.instalar()  # RELOJ-SIN-REPOSO R3: fuente de reposo desde el arranque del check
            flags = check(args.root, args.max_hours)
            lineas, mas = diagnostico(args.root)
            if not args.sin_barrido:
                _kick(args.root)
            for l in lineas:
                print(l)
            for f in flags + mas:
                print(f"FLAG {f}")
            if not flags and not mas:
                print("ok")
            return 1 if (flags or mas) else 0
        elif args.cmd == "pending":
            out = pending(args.root, buzon_propio(args.root, titulo=args.titulo, sesion=args.sesion),
                          sesion=args.sesion)
            if out:
                print(out)
        elif args.cmd == "relevada":
            estado, buzon, vigente = relevo_estado(args.root, args.sesion, args.db)
            if estado == "relevada":
                print(f"relevada {buzon} {vigente}")
            elif estado == "vigente":
                print(f"vigente {buzon}")
            else:
                print("ajena")
        elif args.cmd == "registrar":
            import wakeup.wake as despertar
            entry = despertar.registrar_sesion(args.root, args.buzon, args.harness, args.sesion)
            print(f"{plain(args.buzon)}: {entry['harness']} {entry['id']}")
        else:
            try:
                evento = json.load(sys.stdin)
            except ValueError:
                evento = None
            try:
                sid = evento.get("session_id") if isinstance(evento, dict) else None
                sid = sid if isinstance(sid, str) else None
                if args.root is None:  # IDENTIDAD-POR-REGISTRO: misma primitiva que `relay quien`
                    root, buzon = identidad(os.getcwd(), sid)
                    out = pending(root, buzon, sesion=sid) if buzon else ""
                else:
                    buzon = buzon_propio(args.root)  # hook del harness: solo la variable de entorno
                    out = pending(mailbox_arg(args.root), buzon, sesion=sid) if buzon else ""
            except Exception as e:  # a hook must never block the session
                out = f"[inbox] error: {e}"
            if out:
                print(out.replace("[inbox]", "Buzón", 1))
    except (ValueError, FileNotFoundError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
