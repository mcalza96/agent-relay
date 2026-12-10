#!/usr/bin/env python3
"""One mailbox per PM so they can tell each other what they need to know (references/inbox.md).
Each inbox/<PM>.md is one row per message; the last cell is `unread` until `ack`. `pending` is injected in
PM turns, `check` flags unread mail and runs the diagnostic; see --help for send/read/ack/hook; `relay inbox lanzar` is native. Exit: 0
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

import core.projects as proyectos, core.roles as roles  # AVISO-OBSOLETO-SE-CIERRA
# REPOSO-PEGADO (RUST-93B2): el pegamento con el sistema (sysctl/pmset/caché)
# vive aquí, junto al único llamador (`check`); el parse y el recorte los
# resuelve el motor por el puente que ya existe. `core.reposo.intervalos` ya
# recorta cada par a la ventana que pregunta el reloj.
_REPOSO_NOMBRE = "reposo.json"
_REPOSO_MEMO = None  # None = pasada sin leer; instalar() lo reinicia
_REPOSO_CACHE = None  # <gestion>/.sesiones/reposo.json; lo fija instalar()


def _reposo_pares(texto: str) -> list:
    return [tuple(par) for par in rust_puente.llamar(
        "motor", {"op": "reposo.parse", "texto": texto})["pares"]]


def _reposo_waketime():
    try:
        salida = subprocess.run(
            ["sysctl", "-n", "kern.waketime"], stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, text=True, check=False, timeout=30)
        if salida.returncode != 0:
            return None
        texto = salida.stdout or ""
        inicio = next((i for i in range(len(texto) - 2)
                       if texto[i:i + 3] == "sec"
                       and (i == 0 or not (texto[i - 1].isalnum() or texto[i - 1] == "_"))),
                      None)
        if inicio is None:
            return None
        tras_igual = texto[inicio + 3:].partition("=")[2]
        numero = "".join(
            ch for ch in tras_igual.lstrip(" \t")[:64].split(",")[0].split("}")[0]
            if ch.isdigit())
        return numero or None
    except Exception:
        return None


def _reposo_leer_cache():
    if not _REPOSO_CACHE:
        return None
    try:
        with open(_REPOSO_CACHE, encoding="utf-8") as archivo:
            datos = json.load(archivo)
        return datos if isinstance(datos, dict) else None
    except Exception:
        return None


def _reposo_guardar_cache(waketime, pares):
    if not _REPOSO_CACHE:
        return
    try:
        os.makedirs(os.path.dirname(_REPOSO_CACHE), exist_ok=True)
        temporal = _REPOSO_CACHE + ".tmp"
        with open(temporal, "w", encoding="utf-8") as archivo:
            json.dump({"waketime": waketime, "intervalos": pares}, archivo)
        os.replace(temporal, _REPOSO_CACHE)
    except Exception:
        pass


def _reposo_leer() -> list:
    actual = _reposo_waketime()
    guardado = _reposo_leer_cache() if actual is not None else None
    if (actual is not None and guardado is not None
            and guardado.get("waketime") == actual):
        return guardado.get("intervalos") or []
    try:
        salida = subprocess.run(
            ["pmset", "-g", "log"], stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, text=True, check=False, timeout=30)
        pares = _reposo_pares(salida.stdout or "") if salida.returncode == 0 else []
    except Exception:
        pares = []
    import time as _tiempo
    fin = _tiempo.time()
    recientes = rust_puente.llamar(
        "motor", {"op": "reloj.intervalos", "desde": fin - umbrales.reposo_cache_s,
                  "hasta": fin, "pares": [list(par) for par in pares]})["pares"]
    recientes = [tuple(par) for par in recientes]
    if actual is not None:
        _reposo_guardar_cache(actual, recientes)
    return recientes


def _reposo_fuente(desde, hasta):
    global _REPOSO_MEMO
    if _REPOSO_MEMO is None:
        _REPOSO_MEMO = _reposo_leer()
    return _REPOSO_MEMO


def _instalar_reposo():
    """Publica la fuente, abre una pasada y apunta al JSON de la gestión."""
    global _REPOSO_MEMO, _REPOSO_CACHE
    _REPOSO_MEMO = None
    try:
        gest = proyectos.gestiones()
    except Exception:
        gest = []
    raiz = gest[0] if gest else None
    _REPOSO_CACHE = os.path.join(raiz, ".sesiones", _REPOSO_NOMBRE) if raiz else None
    reposo.FUENTE = _reposo_fuente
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
    pending, age_hours, write_request, devs_procesados,
    status_recibo, read_dev_prompt,
    sesiones_puerto, sesiones_puerto as _sesiones_puerto,
    turno_puerto, contexto_reclamo_puerto,
    estado_puerto, estado_puerto as _estado_puerto, ms_de)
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


_READ = re.compile(r"inbox\.py\s+read\s+(?P<root>\"[^\"]+\"|'[^']+'|\S+)\s+(?P<pm>[\w.-]+)(?![\w.-])")


def _buzon_por_sesion(root: str, sesion: str, db_path: str | None = None) -> tuple[str | None, bool]:
    """(último buzón propio leído, identidad conocida) desde `ultimo_turno` del
    puerto; una lectura de revisión no cuenta si hay identidad. Sin puerto,
    (None, False)."""
    sesion = (sesion or "").strip()
    if not sesion:
        return None, False
    ctx = contexto_reclamo_puerto(root, sesion)
    if ctx is None:
        turno = turno_puerto(root, sesion)
    else:
        # Bounded: only reads and sends left the harness base as raw rows,
        # so parsing below covers just those rows, never the transcript.
        # The `--from` filter mirrors `_signers` (names come only from
        # sends); without it plain commands would pollute `permitidos`.
        turno = {"primer_prompt": texto_usuario(ctx.get("primera")),
                 "prompt": texto_usuario(ctx.get("ultima")),
                 "firmantes": [cmd for fila in ctx.get("firmantes") or []
                               for cmd in commands(fila[0]) if "--from" in cmd],
                 "directorio": ctx.get("directorio") or "",
                 "shell": [cmd for fila in ctx.get("lecturas") or []
                           for cmd in commands(fila[0])]}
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


def buzon_propio(root: str, titulo: str | None = None, sesion: str | None = None,
                 db_path: str | None = None) -> str | None:
    """Buzón propio: AGENT_RELAY_BUZON o el título exacto; con identidad conocida
    el candidato debe estar entre destinatarios/firmantes, sin ella la última
    lectura y luego el título."""
    records = sesiones(root) if sesion else None
    # M-6781: a registered session is its own mailbox. AGENT_RELAY_BUZON can leak
    # into the shared opencode service (whoever restarted it), and then every
    # session there would act as that PM; the registry wins over the env.
    if records is not None:
        for pm, entry in records.items():
            if entry["id"] == sesion and not entry.get("creating"):
                return pm
    env = (os.environ.get("AGENT_RELAY_BUZON") or "").strip()
    if env:
        return env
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
    # FILES-SOLO-SOLAPE: retired `files` never reaches here; `validar` refuses
    # it outright, so there is no routes suffix to append anymore.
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
from worktree.freeze import exigir_descongelado  # noqa: E402
from messaging.store import launch_lock_unico as launch_lock  # noqa: E402,E501


def _reloj_plan() -> tuple[int | None, float]:
    """(minutos locales del día, epoch): el `ahora` que el gather necesita."""
    ahora = datetime.datetime.now().astimezone()
    return ahora.hour * 60 + ahora.minute, ahora.timestamp()


def _base_plan(gestion: str) -> dict:
    """Entradas del gather resueltas en el borde (PY-CUT-LAUNCHER-BOARD: el
    puente `board.launchable` murió; los llamadores arman la carga aquí y el
    `relay` nativo decide en `plan.*`)."""
    import tempfile
    minutos, epoch = _reloj_plan()
    carga: dict = {"gestion": str(gestion),
                   "memo_dir": os.path.join(tempfile.gettempdir(), "agent-relay-demanda-memo"),
                   "registros_linea": sorted(_registros_por_linea(gestion)),
                   "estados": _estados_pedido(gestion)}
    casa = os.environ.get("AGENT_RELAY_DIR") or None
    if casa is not None:
        carga["casa"] = casa
    if minutos is not None:
        carga["ahora_min"] = minutos
    carga["ahora_epoch"] = epoch
    return carga


def _registros_por_linea(gestion: str) -> set[str]:
    """REGISTROS-POR-LINEA: Files que no bloquean choque ni congelamiento."""
    from core import receipt_contract
    g = os.path.realpath(gestion)
    repo = next((e["repo"] for e in proyectos.leer().values()
                 if os.path.realpath(e.get("gestion", "")) == g), "")
    return receipt_contract.registros_por_linea(repo) if repo else set()


def _estados_pedido(gestion: str) -> dict[str, str]:
    """Vida de cada pedido del log, resuelta aquí (`motor.estado_recibo`)."""
    from messaging import store as motor
    root = os.path.join(str(gestion), "inbox")
    try:
        registros = launch_records(root)
    except (OSError, ValueError):
        return {}
    estados = {}
    for entry in registros:
        if not isinstance(entry, dict):
            continue
        pid = entry.get("id")
        if not pid:
            continue
        try:
            estados[pid] = motor.estado_recibo(root, entry)
        except Exception:  # noqa: BLE001 -- sin vida legible no se inventa bloqueo
            continue
    return estados


def _filas_plan(gestion: str, op: str) -> list[dict]:
    """Filas nativas de `op` (`plan.lanzables` o `plan.sin_cupo`)."""
    carga = _base_plan(gestion)
    carga["op"] = op
    return rust_puente.llamar("lanzables", carga)["filas"]

# M-2381/M-2354: `inbox` es la fachada; los lectores ajenos usan estos puertos.
# RUST-32: lecturas mudadas desde `messaging.opportunities` y `messaging.watch`
# (borrados). Los avisos viven en `relay avisos pasar`; aquí solo quedan las
# lecturas que usan el tablero, las vistas y el despertar. Sin lógica nueva.
OPO_TERMINAL = ("closed", "dropped", "descartado", "fusionado")

ESTADO_CHECK = ".check-estado.json"  # registro de enviados (sin duplicar nivel)
TICKET_RE = re.compile(r"([A-Za-z0-9]+(?:-[A-Za-z0-9]+)*)")


def _linea_en_main(project: str, branch: str, base: str | None) -> str | None:
    """SHA de main si el head ya está ahí; None si activa (o duda), '' si la rama no existe.

    RUST-66 (3a/2): puente temporal a `relay request line` (relay-request::lineas).
    """
    return rust_puente.llamar("request line", {"op": "line.en_main", "project": project or "",
                                               "branch": branch or "", "base": base})["en_main"]


def _lineas_abiertas(root: str) -> list[dict]:
    """Líneas activas de `.lineas/*.json` (RUST-66 3a/2: relay-request::lineas::abiertas)."""
    return rust_puente.llamar("request line", {"op": "line.abiertas", "root": str(root)})["lineas"]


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
    return f"relay status marcar {gestion} {t} dropped --nota <porque>"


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


def _obligaciones_abiertas(root: str) -> set[tuple[str, str]]:
    """(buzón, M-NNN) de cada obligación abierta en `eventos.db`: la fila que
    `relay inbox send` abre al entregar un pedido de acción y que el motor
    cierra por respuesta o por evento (OBLIGATIONS-ONE-STORE). Sin base: vacío."""
    import sqlite3
    ruta = os.path.join(root, ".relay", "eventos.db")
    if not os.path.exists(ruta):
        return set()
    try:
        with contextlib.closing(sqlite3.connect(f"file:{ruta}?mode=ro", uri=True)) as base:
            return set(base.execute(
                "SELECT para, id FROM encargos WHERE cerrada_ts IS NULL"))
    except sqlite3.Error:
        return set()


def decisiones_pendientes(root: str, corte: datetime.datetime) -> list[tuple[str, Message]]:
    """Pendientes que exigen acción: las obligaciones abiertas de `eventos.db`,
    con su mensaje. Ningún patrón sobre el texto decide qué está pendiente."""
    abiertas = _obligaciones_abiertas(root)
    if not abiertas:
        return []
    return [(pm, m) for pm in mailboxes(root) for m in messages(root, pm)
            if (pm, m.id) in abiertas and _desde_corte(m, corte)]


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

    RUST-70-STATUS: the board is native; one bridge call derives every row
    (`relay status filas_derivadas`). `lector` no longer memos the refresh:
    the native pass gathers once per call.
    """
    try:
        filas = rust_puente.llamar("status", {"op": "filas_derivadas", "gestion": gestion})["filas"]
    except Exception:
        return []
    return [(f.get("epic", ""), f.get("ticket", ""), list(f.get("celdas", []))) for f in filas
            if f.get("ticket")]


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


def _dev_buzon_vivo(root: str, buzon: str) -> bool:
    """Pedido vigente con sesión activa para este buzón, según `sesiones`/`estado` del puerto."""
    # RUST-70-STATUS: prune `.wakes.log` in place (7-day retention, monthly
    # file next to it) instead of importing the deleted archive module.
    try:
        vivo = os.path.join(root, ".wakes.log")
        if os.path.getsize(vivo) > 256 * 1024:  # como `tick.log`
            with open(vivo, encoding="utf-8") as f:
                lineas = f.read().splitlines()
            ahora = datetime.datetime.now().astimezone().timestamp()
            quedan, por_mes = [], {}
            for linea in lineas:
                partes = linea.split(None, 3)
                sello = None
                if partes:
                    # Like `records.sello_linea`: a bare date is NOT a stamp.
                    try:
                        sello = float(partes[0]) if float(partes[0]) > 0 else None
                    except ValueError:
                        sello = None
                    if sello is None and len(partes) >= 3:
                        try:
                            sello = datetime.datetime.strptime(
                                " ".join(partes[:3]), "%Y-%m-%d %H:%M %z").timestamp()
                        except ValueError:
                            pass
                if sello is None or sello > ahora - 7 * 86400:
                    quedan.append(linea)
                else:
                    mes = datetime.datetime.fromtimestamp(sello).strftime("%Y-%m")
                    por_mes.setdefault(mes, []).append(linea)
            for mes, filas in por_mes.items():
                destino = os.path.join(os.path.dirname(vivo), "archivo", f"wakes-{mes}.log")
                os.makedirs(os.path.dirname(destino), exist_ok=True)
                with open(destino, "a", encoding="utf-8") as f:
                    f.write("\n".join(filas) + "\n")
            if por_mes:
                with open(vivo, "w", encoding="utf-8") as f:
                    f.write("\n".join(quedan) + ("\n" if quedan else ""))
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
    """RUST-32: notices drain from the transition log; `relay avisos pasar`
    also reminds and escalates the open obligations (OBLIGATIONS-ONE-STORE).
    The `[al-dueño]` alarm stays here."""
    today = today or datetime.datetime.now().astimezone()
    lineas, flags = _pasar_avisos(root)
    try:
        estado = _cargar_estado(root)
        corte = _corte_arranque(estado, today)
        memo: dict = {}
        asis = al_dueno.asistente(root)
        la, fa = al_dueno.alarma(root, corte, today, asis, memo=memo)
        lineas.extend(la)
        flags.extend(fa)
        try:
            gestion = _gestion_de(root)
            if gestion:
                for _item in _filas_plan(gestion, "plan.lanzables"):
                    if _item.get("motivo") is None:
                        lineas.append(f"lanzable: {_item['ticket']} ({', '.join(_item.get('files', []))})")
        except Exception:
            pass
        _guardar_estado(root, estado)
    except Exception:
        pass
    return lineas, flags


def _sin_registro_nativo(root: str, today) -> list[str]:
    """Gestiones con correo viejo sin registrar, por el nativo (`inbox check`).

    Sin puente o sin binario no hay sección (best-effort, como `_pasar_avisos`):
    el `relay inbox check` nativo es el que la cubre en producción.
    """
    try:
        salida = rust_puente.llamar("inbox", {"accion": "check", "root": root,
                                              "max_horas": 1e9,
                                              "cuando": today.strftime(FMT)})
    except Exception:
        return []
    flags = salida.get("flags") if isinstance(salida, dict) else None
    if not isinstance(flags, list):
        return []
    return [f for f in flags if isinstance(f, str) and f.startswith("sin registro:")]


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
    flags.extend(_sin_registro_nativo(root, today))
    flags.extend(alarma_servicio())
    return flags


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
    s.add_argument("--re", default=None, help="M-NNN of the [encargo] this answers (closes it; ack never does)")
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
    c = sub.add_parser("check", help="flag messages unread for too long")
    c.add_argument("root")
    c.add_argument("--max-hours", type=float, default=4)
    h = sub.add_parser("hook", help="for a harness hook: prints `pending`, never fails")
    h.add_argument("root", nargs="?", default=None,
                   help="carpeta de buzones; sin ella se resuelve desde el cwd")
    g = sub.add_parser("registrar", help="da de alta la sesion de este buzon en su harness")
    g.add_argument("root")
    g.add_argument("buzon")
    g.add_argument("--harness", required=True,
                   help="nombre del adapter; el harness del servicio usa su alta propia --pm")
    g.add_argument("--sesion", required=True, help="id de sesion en ese harness")
    args = ap.parse_args(argv)

    try:
        if args.cmd != "hook":  # a hook never fails
            args.root = mailbox_arg(args.root, create=args.cmd == "send")
        if args.cmd == "send":
            if (args.msg is None) == (args.text is None):
                raise ValueError("send necesita el texto posicional o --msg, no ambos ni ninguno")
            if args.pide:
                print(pedir(args.root, args.pide, args.ticket,
                            args.msg if args.msg is not None else args.text,
                            args.sender, args.head, args.reemplazo))
                return 0
            if not args.to:
                raise ValueError("send necesita --to (o --pide)")
            # La validación del destinatario la hace el nativo antes de escribir.
            print(send(args.root, args.to, args.sender, args.msg if args.msg is not None else args.text, re=args.re))
        elif args.cmd == "read":
            print(read(args.root, args.pm, todos=args.todos))
        elif args.cmd == "ack":
            missing = ack_propio(args.root, args.pm, args.ids, sesion=args.sesion)
            if missing:
                print(f"not found: {' '.join(missing)}", file=sys.stderr)
                return 2
            print("ok")
        elif args.cmd == "check":
            _instalar_reposo()  # RELOJ-SIN-REPOSO R3: fuente de reposo desde el arranque del check
            flags = check(args.root, args.max_hours)
            lineas, mas = diagnostico(args.root)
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
