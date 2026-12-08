#!/usr/bin/env python3
"""`observa <gestion>`: tabla de mecanismos de observabilidad (OBSERVA).

Puente RUST-84C: la reunión sigue en Python (una lectura por fuente desde
el catálogo, sin subprocesos salvo `observa escapes`); la derivación vive
en el binario (`relay observar indicadores|dev-filas|dev-tabla`). Los
parsers de cada log, `lee_buzon`, `observa_escapes` y el drenado de devs
quedan acá porque leen archivos; medianas, tops y textos salen del nativo.
"""

from __future__ import annotations

from core import paths as _paths
from core import rust_puente as _puente
import datetime
import glob
import json
import os
import re
import statistics
import subprocess

import core.signatures as firmas
import core.records as registros
from worktree.state import recibos as leer_recibos
from core.paths import queue_dir  # COLA-RUTA-EN-CORE: la ruta de la cola es capa 0
from wakeup.token_samples import (
    MUESTRA_INTERVALO_S, _dev_lector_puerto,
    muestrear_tokens, ruta_muestras, totales_sesion,
)  # noqa: F401 (los tests llegan por el alias `observe.observe_devs`)

# DREAM-PODA: punto único en `firmas` (antes copiados acá y en `dream.py`).
_repo_dream = firmas._repo_dream
_parse_iso = firmas._parse_iso
_consciente = firmas._consciente
_p90 = firmas._p90


# OBSERVA § (dueño, ticket OBSERVA): los parsers de cada log viven acá
# (el de `.bloqueos.log` se reutiliza desde `firmas`, punto único).
_SOLO_LECTURA = re.compile(r"^\s*(grep|ls)\b")
_ESCAPE_RE = re.compile(r"fix|revert|corrige", re.IGNORECASE)
_PR_RE = re.compile(r"(?:pull request\s+)?#(\d+)", re.IGNORECASE)
_ZOMBIS_RE = re.compile(r"zombis\s*=\s*(\d+)", re.IGNORECASE)
_DIA_RE = re.compile(r"(\d{4}-\d{2}-\d{2})")


def _dia(ts: str) -> str:
    """AAAA-MM-DD del sello o 'sin-fecha' (nunca inventa fecha)."""
    dt = _parse_iso(ts) if isinstance(ts, str) else None
    if dt is not None:
        return dt.date().isoformat()
    m = _DIA_RE.search(ts or "")
    return m.group(1) if m else "sin-fecha"


def _linea_dia(linea: str) -> str:
    """Día del primer token (`fecha sid ...`); las líneas rotas no aportan."""
    partes = linea.split(None, 1)
    return _dia(partes[0]) if partes else "sin-fecha"


def observa_bloqueos(texto: str | None) -> dict | None:
    """Bloqueos por día y regla desde `.bloqueos.log` (None = ausente).

    Parser punto único (`firmas._linea_bloqueo`): `fecha sid "cmd" regla`.
    `solo_lectura` = segundo-plano sobre `grep`/`ls`; `inbox_py` = sobre
    `inbox.py` (candidatos a falso positivo de la fila 1 del catálogo).
    """
    if texto is None:
        return None
    por_dia: dict[str, dict] = {}
    por_regla: dict[str, int] = {}
    segundo = solo = inbox_py = noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        if linea.rstrip().endswith("segundo-plano"):
            # Líneas pre-DREAM-F7 con `"` sin escapar (p. ej. `grep "import …"`):
            # `firmas` las corta mal; la cola manda (el guard no agrega
            # detalle a esta regla).
            parsed = firmas._linea_bloqueo(linea)
            cmd = parsed[1] if parsed else ""
            regla = "segundo-plano"
        else:
            parsed = firmas._linea_bloqueo(linea)
            if parsed is None:
                # Línea vieja que ni siquiera parsea: la cola manda si
                # nombra una regla del catálogo (`…"" pkill-bloqueado`).
                cola = linea.rpartition('"')[2].split()
                if cola and cola[0] in firmas.REGLAS_GUARD:
                    cmd, regla = "", cola[0]
                else:
                    noparse += 1
                    continue
            else:
                _, cmd, regla = parsed
                if regla not in firmas.REGLAS_GUARD:
                    # Misma clase de línea vieja con otra regla: la cola
                    # manda si nombra una regla del catálogo.
                    cola = linea.rpartition('"')[2].split()
                    if cola and cola[0] in firmas.REGLAS_GUARD:
                        regla = cola[0]
                        cmd = ""
        dia = _linea_dia(linea)
        d = por_dia.setdefault(dia, {"bloqueos": 0, "segundo_plano": 0})
        d["bloqueos"] += 1
        por_regla[regla] = por_regla.get(regla, 0) + 1
        if regla == "segundo-plano":
            segundo += 1
            d["segundo_plano"] += 1
            if _SOLO_LECTURA.match(cmd or ""):
                solo += 1
            if "inbox.py" in (cmd or ""):
                inbox_py += 1
    return {"segundo_plano": segundo, "por_dia": por_dia,
            "por_regla": por_regla, "solo_lectura": solo,
            "inbox_read": inbox_py, "no_parsean": noparse}



def observa_wakes(texto: str | None) -> dict | None:
    """`.wakes.log`: despertares (`woke … for`) más otras líneas de actividad.

    `wakes` = solo despertares reales; `lineas` = todo lo bien formado
    (reap, skipped, borrado también ocupan el log); el resto no parsea.
    """
    if texto is None:
        return None
    por_dia: dict[str, int] = {}
    por_buzon: dict[str, int] = {}
    otras: dict[str, int] = {}
    mensajes = noparse = 0
    for ev in registros.analizar_wakes(texto):
        if not ev["valida"]:
            noparse += 1
            continue
        if not ev["woke"]:
            otras[ev["tipo"]] = otras.get(ev["tipo"], 0) + 1
            continue
        dia = _dia(ev["sello"])
        por_dia[dia] = por_dia.get(dia, 0) + 1
        por_buzon[ev["buzon"]] = por_buzon.get(ev["buzon"], 0) + 1
        mensajes += len(ev["ids"])
    lineas = sum(por_dia.values()) + sum(otras.values())
    return {"wakes": sum(por_dia.values()), "lineas": lineas,
            "por_dia": por_dia, "por_buzon": por_buzon,
            "otras": otras, "mensajes": mensajes, "no_parsean": noparse}


def observa_wake_bloqueos(texto: str | None) -> dict | None:
    """`buzon ticket` por línea desde `.wake-bloqueos.log`."""
    if texto is None:
        return None
    por_buzon: dict[str, int] = {}
    noparse = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        partes = linea.split()
        if len(partes) < 2:
            noparse += 1
            continue
        por_buzon[partes[0]] = por_buzon.get(partes[0], 0) + 1
    return {"total": sum(por_buzon.values()), "por_buzon": por_buzon,
            "no_parsean": noparse}


def _latencias_buzon(mensajes, fmt: str) -> list[float]:
    """Segundos de enviado a leído (sin-leer e inválidos fuera, piso 0)."""
    out = []
    for m in mensajes:
        if m.unread:
            continue
        try:
            env = datetime.datetime.strptime(m.sent, fmt)
            lei = datetime.datetime.strptime(m.read, fmt)
        except ValueError:
            continue
        out.append(max(0.0, (lei - env).total_seconds()))
    return out


def lee_buzon(gestion: str, buzon: str) -> list:
    """Mensajes de un buzón: el vivo + `inbox/archivo/<buzón>-AAAA-MM.md`.

    Punto único del recorrido (MEDIR-BUZON): lo usan `observa_ack` y `medir`.
    Reutiliza `inbox.parse` y `ARCHIVED`, así que no hay segundo lector ni
    segundo formato. Solo lee: ni crea ni toca archivos.
    """
    import messaging.mailbox as inbox_mod
    raiz = os.path.join(gestion, "inbox")
    mensajes = list(inbox_mod.messages(raiz, buzon))
    try:
        archivados = glob.glob(os.path.join(raiz, "archivo", "*.md"))
    except OSError:
        archivados = []
    for path in sorted(archivados):
        m = inbox_mod.ARCHIVED.match(os.path.basename(path))
        if not m or m.group("pm") != buzon:
            continue
        try:
            with open(path, encoding="utf-8") as f:
                texto = f.read()
        except OSError:
            continue
        mensajes.extend(inbox_mod.parse(texto))
    return mensajes


def observa_ack(gestion: str) -> dict:
    """Latencia de envío a ack por buzón (buzón vivo + archivo).

    Reutiliza `lee_buzon` (punto único del recorrido) y `inbox.FMT`. Sin
    buzones = {} (el mecanismo sale ciego en `observa`).
    """
    import messaging.mailbox as inbox_mod
    raiz = os.path.join(gestion, "inbox")
    if not os.path.isdir(raiz):
        return {}
    buzzes = set(inbox_mod.mailboxes(raiz))
    try:
        archivados = glob.glob(os.path.join(raiz, "archivo", "*.md"))
    except OSError:
        archivados = []
    for path in archivados:
        m = inbox_mod.ARCHIVED.match(os.path.basename(path))
        if m:
            buzzes.add(m.group("pm"))
    out = {}
    for buzon in sorted(buzzes):
        lats = sorted(_latencias_buzon(lee_buzon(gestion, buzon), inbox_mod.FMT))
        if lats:
            out[buzon] = {"n": len(lats),
                          "mediana_s": statistics.median(lats),
                          "p90_s": _p90(lats)}
    return out


def observa_zombis(texto: str | None) -> dict | None:
    """Máximo de zombis por día desde `.zombis-pty.log` (None = ausente).

    Formato mínimo propuesto: `<stamp> zombis=<n> [reinicio …]`.
    """
    if texto is None:
        return None
    max_dia: dict[str, int] = {}
    reinicios = total = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        m = _ZOMBIS_RE.search(linea)
        if m is None:
            continue
        total += 1
        dia = _linea_dia(linea)
        max_dia[dia] = max(int(m.group(1)), max_dia.get(dia, 0))
        if "reinicio" in linea.lower():
            reinicios += 1
    return {"max_dia": max_dia, "reinicios": reinicios, "total": total}


def observa_vigilante(texto: str | None) -> dict | None:
    """Destrabes e interrupciones desde `.vigilante-turnos.log`.

    Formato mínimo propuesto: `<stamp> destrabe|interrupcion …`.
    """
    if texto is None:
        return None
    por_dia: dict[str, int] = {}
    destrabes = interrupciones = 0
    for linea in texto.splitlines():
        if not linea.strip():
            continue
        bajo = linea.lower()
        if "destrabe" in bajo:
            destrabes += 1
        elif "interrupcion" in bajo or "interrupción" in bajo:
            interrupciones += 1
        else:
            continue
        dia = _linea_dia(linea)
        por_dia[dia] = por_dia.get(dia, 0) + 1
    return {"destrabes": destrabes, "interrupciones": interrupciones,
            "por_dia": por_dia}


def observa_entregas(gestion: str) -> dict:
    """Recibos del lector único: estado y despliegue (fila 27)."""
    por_status: dict[str, int] = {}
    por_despliegue: dict[str, int] = {}
    con_pr = total = 0
    ilegibles: list = []
    for _pid, datos, _path in leer_recibos(os.path.join(gestion, "inbox"),
                                           ilegibles):
        total += 1
        estado_recibo = str(datos.get("status"))
        por_status[estado_recibo] = por_status.get(estado_recibo, 0) + 1
        desp = datos.get("despliegue")
        estado = desp.get("estado") if isinstance(desp, dict) else None
        por_despliegue[str(estado)] = por_despliegue.get(str(estado), 0) + 1
        if datos.get("pr") is not None:
            con_pr += 1
    return {"total": total, "por_status": por_status,
            "por_despliegue": por_despliegue, "con_pr": con_pr,
            "sin_desplegar": por_despliegue.get("sin_estado", 0),
            "no_parsean": len(ilegibles)}



def _mencion_pr(texto: str | None) -> int | None:
    m = _PR_RE.search(texto or "")
    return int(m.group(1)) if m else None


def _origen_por_blame(repo: str, sha: str, archivos: list[str]) -> int | None:
    """PR que introdujo el bug: blame del padre sobre las líneas que el fix
    quita (`git blame -L` por hunk borrado); el origen más repetido manda.
    Sin líneas quitadas o sin mención en el origen = None (sin atribuir)."""
    from collections import Counter
    origenes: Counter = Counter()
    for archivo in archivos:
        try:
            r = subprocess.run(
                ["git", "show", "-U0", "--format=", sha, "--", archivo],
                cwd=repo, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode != 0:
            continue
        for linea in r.stdout.splitlines():
            if not linea.startswith("@@ "):
                continue
            m = re.match(r"@@ -(\d+)(?:,(\d+))?", linea)
            if not m or int(m.group(2) or "1") <= 0:
                continue
            ini, n = int(m.group(1)), int(m.group(2) or "1")
            try:
                b = subprocess.run(
                    ["git", "blame", "-L", f"{ini},+{n}", f"{sha}^",
                     "--", archivo],
                    cwd=repo, capture_output=True, text=True, timeout=60)
            except (OSError, subprocess.SubprocessError):
                continue
            if b.returncode != 0:
                continue
            for bl in b.stdout.splitlines():
                h = bl.split(" ", 1)[0].lstrip("^")
                if re.fullmatch(r"[0-9a-f]{7,40}", h) and not h.startswith(sha):
                    origenes[h] += 1
    for origen, _ in origenes.most_common():
        try:
            r = subprocess.run(
                ["git", "log", "-1", "--format=%s", origen],
                cwd=repo, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0 and r.stdout.strip() != sha:
            pr = _mencion_pr(r.stdout)
            if pr is not None:
                return pr
    return None


def observa_escapes(repo: str, dias: int = 7) -> list[dict]:
    """Fix/revert sobre código mergeado (fila 20): `git log` de `dias` días.

    Atribuye por mención `#N` en el mensaje o por blame de las líneas que
    el fix quita; lo demás sale «sin atribuir», sin adivinar.
    """
    r = subprocess.run(
        ["git", "log", f"--since={dias} days ago",
         "--format=%H%x00%s%x00%cI"], cwd=repo,
        capture_output=True, text=True, timeout=120)
    if r.returncode != 0:
        raise ValueError(f"sin git log en {repo}: {r.stderr.strip()[:120]}")
    fijos = []
    for linea in r.stdout.splitlines():
        partes = linea.split("\x00")
        if len(partes) != 3:
            continue
        sha, titulo, _ = partes
        if not _ESCAPE_RE.search(titulo):
            continue
        pr = _mencion_pr(titulo)
        if pr is None:
            try:
                fr = subprocess.run(
                    ["git", "show", "--format=", "--name-only", sha],
                    cwd=repo, capture_output=True, text=True, timeout=60)
            except (OSError, subprocess.SubprocessError):
                fr = None
            archivos = ([a for a in (fr.stdout.splitlines() if fr
                                     and fr.returncode == 0 else [])
                         if a.strip()]
                        if fr is not None else [])
            pr = _origen_por_blame(repo, sha, archivos)
        fijos.append({"sha": sha, "titulo": titulo,
                      "pr": pr if pr is not None else "sin atribuir"})
    return fijos



def _ausente(gestion, nombre):
    """¿Falta en la gestión el registro del catálogo que alimenta la fila?"""
    return nombre is not None and not os.path.isfile(registros.ruta(gestion, nombre))


def _contexto(gestion):
    """Lee cada fuente UNA vez desde el catálogo, sin lanzar subprocesos.

    `observa_escapes` (git log y blame) queda fuera de la tabla: vive en
    `dream.py observa escapes`.
    """
    if not os.path.isdir(gestion):
        raise ValueError(f"sin gestión: {gestion}")
    leer = lambda n: registros.texto(gestion, n)
    gates, reap = registros.filas_jsonl(gestion, "gates"), registros.filas_jsonl(gestion, "reap")
    try:
        ack = observa_ack(gestion)
    except (ValueError, OSError):
        ack = {}
    return {"gestion": gestion, "gates_ev": gates, "reap_ev": reap, "ack": ack,
            "bloq": observa_bloqueos(leer("bloqueos")),
            "wakes": observa_wakes(leer("wakes")),
            "wbloq": observa_wake_bloqueos(leer("wake-bloqueos")),
            "zombis": observa_zombis(leer("zombis")),
            "vig": observa_vigilante(leer("vigilante")),
            "entregas": observa_entregas(gestion)}


def _pendientes_espera(gestion, today=None):
    """Edades (h) de los `[decisión-dueño]`/`[bloqueo]` sin responder.

    Un solo lector: `inbox._decisiones_pendientes`, el mismo con que
    `inbox.diagnostico`/`check` arman «decisión pendiente … hace N h». No se
    abre un segundo parseo de buzones. `observa` solo mide: el corte se calcula
    sobre una copia del estado, sin escribir `.check-estado.json`. Si el corte
    aún no se fijó, se toma el origen de los tiempos para no perder pendientes
    anteriores a la primera corrida de `check`.
    """
    import messaging.mailbox as inbox  # diferido: `inbox` importa módulos que importan `observa`
    today = today or datetime.datetime.now().astimezone()
    root = os.path.join(gestion, "inbox")
    estado = inbox._cargar_estado(root)
    corte = inbox._corte_arranque(
        dict(estado), datetime.datetime(1970, 1, 1, tzinfo=datetime.timezone.utc))
    vistos, edades = set(), []
    for _pm, m in inbox._decisiones_pendientes(root, corte):
        clave = (m.id, m.sender, m.sent, m.text)  # la copia del dueño no suma dos veces
        if clave in vistos:
            continue
        vistos.add(clave)
        age = inbox.age_hours(m.sent, today)
        if age is not None:
            edades.append(age)
    return edades


def _blocked_edades(gestion, ahora=None):
    """Antigüedad (h) de los `*.blocked` de la cola de `inbox` por `ts` (o mtime)."""
    ahora = ahora if ahora is not None else datetime.datetime.now().astimezone().timestamp()
    edades = []
    for path in glob.glob(os.path.join(queue_dir(os.path.join(gestion, "inbox")), "*.blocked")):
        ts = None
        try:
            with open(path, encoding="utf-8") as f:
                ts = registros.epoch(json.load(f).get("ts"))
        except (OSError, ValueError, AttributeError):
            ts = None
        if ts is None:
            try:
                ts = os.path.getmtime(path)
            except OSError:
                continue
        edades.append(max(0.0, (ahora - ts) / 3600))
    return edades


# Fuentes del catálogo que alimentan filas (nombres en REGISTROS).
_FUENTES = ("bloqueos", "gates", "reap", "aprobaciones", "wakes",
            "wake-bloqueos", "zombis", "vigilante")


def _payload(gestion):
    """Drenado para el binario: el contexto más edades y presencias."""
    c = _contexto(gestion)
    ent = c["entregas"]
    # Los objetos JSON no conservan orden y la tabla imprime `str(dict)`:
    # los conteos viajan como pares en orden de primera vista.
    ent["por_status"] = list(ent["por_status"].items())
    ent["por_despliegue"] = list(ent["por_despliegue"].items())
    c["espera_edades"] = _pendientes_espera(gestion)
    c["bloqueo_edades"] = _blocked_edades(gestion)
    c["presentes"] = {n: not _ausente(gestion, n) for n in _FUENTES}
    return c


def _nativo(operacion, carga):
    """Llama al binario; el fallo llega como ValueError (lo atrapa `main`)."""
    try:
        return _puente.llamar(f"observar {operacion}", carga)
    except RuntimeError as e:
        raise ValueError(f"nativo observar {operacion}: {e}") from e


def observa(gestion):
    """Tabla de mecanismos con fuente + ciegos (solo mide, sale 0)."""
    c = _payload(gestion)
    L = [f"observa: {gestion}"]
    if glob.glob(os.path.join(gestion, "epic-*", "tickets", "HARNESS-MATRIZ.md")):
        try:
            import sys
            sys.path.insert(0, str(_paths.SCRIPTS))
            import harness as puerto
            for nombre in puerto.adaptadores(puerto._dir_adapters()):
                m = puerto.validar_matriz(puerto.cargar(puerto._dir_adapters(), nombre), nombre)
                L.append(f"harness {nombre}: pendientes={sum(v['estado'] == 'pendiente' for v in m.values())} no-soporta={sum(v['estado'] == 'no-soporta' for v in m.values())}")
        except (ImportError, OSError, ValueError):
            L.append("harness: matriz no disponible")
    sal = _nativo("indicadores", {"contexto": c})
    L.extend(sal["lineas"])
    return "\n".join(L) + "\n"


def indicadores(gestion):
    """Snapshot estructurado; una fuente ausente se representa como ciega."""
    sal = _nativo("indicadores", {"contexto": _payload(gestion)})
    return sal["snapshot"]


# DEV-TOKENS (dueño 2026-11-24): por pedido del dev, dónde gasta: turnos,
# contexto, tokens, herramientas y costo acumulado. El pedido sale del recibo
# en la cola de `inbox` (log con `session`); la sesión se lee por el puerto
# (`detalle_sesion`, capacidad HISTORIAL). Un harness sin lector informa
# «sin datos», nunca ceros inventados. Solo lee (base en modo ro por el
# adapter) y escribe el detalle en `<gestion>/observabilidad/`; no toca
# buzones ni sesiones. La derivación vive en el binario
# (`relay observar dev-filas|dev-tabla`); acá solo el drenado y el archivo.
_DEV_ENTREGADO = frozenset({"delivered", "finished", "closed", "verified",
                            "reported"})
_DEV_DEVUELTO = frozenset({"superseded", "returned"})
_DEV_DESCARTADO = frozenset({"descartado", "dropped", "abortado"})


def _dev_resultado(status) -> str:
    """Resultado del pedido desde el estado del recibo (lector único)."""
    if status in _DEV_ENTREGADO:
        return "entregado"
    if status in _DEV_DEVUELTO:
        return "devuelto"
    if status in _DEV_DESCARTADO:
        return "descartado"
    return "en curso"


def _dev_pedidos(root: str, desde=None) -> list[dict]:
    """Pedidos con sesión del log de la cola (uno por id, el último manda),
    filtrados por `ts >= desde` cuando hay fecha (sin ts parseable no se
    excluye nada: no se inventa antigüedad)."""
    import messaging.mailbox as inbox_mod
    por_id: dict[str, dict] = {}
    for e in inbox_mod.launch_records(root):
        if isinstance(e, dict) and e.get("id") and e.get("session"):
            por_id[e["id"]] = e
    pedidos = list(por_id.values())
    if desde is not None:
        viejos = []
        for e in pedidos:
            ts = _parse_iso(e.get("ts")) if isinstance(e.get("ts"), str) else None
            if ts is None or _consciente(ts) >= desde:
                viejos.append(e)
        pedidos = viejos
    return pedidos


def _dev_recibo(root: str, pid: str):
    """Estado del recibo del pedido, o None sin recibo legible (lector único)."""
    return next((datos.get("status") for rid, datos, _ in leer_recibos(root)
                 if rid == pid), None)



def observa_devs(gestion: str, desde: str | None = None,
                 crear_lector=None) -> str:
    """`observa devs <gestion> [--desde FECHA]`: gasto por pedido del dev.

    Una fila por pedido con sesión en el log de la cola de `inbox` (ticket, PM,
    resultado, turnos, duración, contexto primero/p50/máx/último, tokens,
    compactaciones, herramientas, corridas de tests, read sin rango,
    relecturas y costo acumulado bytes × turnos que quedan). La sesión se
    lee por el puerto; sin lector o sin fila observable el pedido sale
    «sin datos». En pantalla la agregada (≤2 KB); el detalle por pedido va
    a `<gestion>/observabilidad/devs-<fecha>.jsonl`. `crear_lector` es el
    doble de los tests (por defecto, el puerto real).
    """
    root = os.path.join(gestion, "inbox")
    if not os.path.isdir(gestion):
        raise ValueError(f"sin gestión: {gestion}")
    if not os.path.isdir(root):
        raise ValueError(f"sin buzón en {gestion}")
    fecha_desde = None
    if desde:
        fecha_desde = _parse_iso(desde)
        if fecha_desde is None:
            try:
                fecha_desde = _parse_iso(desde + "T00:00:00")
            except Exception:
                fecha_desde = None
        if fecha_desde is None:
            raise ValueError(f"--desde inválido: {desde!r} (ISO o AAAA-MM-DD)")
        fecha_desde = _consciente(fecha_desde)
    crear = crear_lector or _dev_lector_puerto
    import harness as puerto
    lectores: dict = {}
    pedidos = []
    from worktree.state import lanzar_modulo
    lanzar = lanzar_modulo()
    for pedido in _dev_pedidos(root, fecha_desde):
        nombre = pedido.get("harness") or lanzar._dev_config(pedido.get("project") or root)[0]  # registros viejos: null
        resultado = _dev_resultado(_dev_recibo(root, pedido["id"]))
        if not nombre:
            pedidos.append({"pedido": pedido, "detalle": None,
                            "resultado": resultado,
                            "motivo": "harness sin lector"})
            continue
        if nombre not in lectores:
            try:
                lectores[nombre] = crear(nombre, root)
            except Exception as e:
                lectores[nombre] = e
        lector = lectores[nombre]
        if isinstance(lector, Exception):
            pedidos.append({"pedido": pedido, "detalle": None,
                            "resultado": resultado,
                            "motivo": f"harness sin lector: {lector}"})
            continue
        try:
            detalle = lector.detalle_sesion(pedido["session"])
        except puerto.NoSoportado:
            pedidos.append({"pedido": pedido, "detalle": None,
                            "resultado": resultado,
                            "motivo": "harness sin lector"})
            continue
        except Exception as e:
            pedidos.append({"pedido": pedido, "detalle": None,
                            "resultado": resultado, "motivo": str(e)[:160]})
            continue
        pedidos.append({"pedido": pedido, "detalle": detalle or {},
                        "resultado": resultado, "motivo": None})
    filas = _nativo("dev-filas", {"pedidos": pedidos})["filas"]
    hoy = datetime.date.today().isoformat()
    rel = os.path.join("observabilidad", f"devs-{hoy}.jsonl")
    destino = os.path.join(gestion, rel)
    os.makedirs(os.path.dirname(destino), exist_ok=True)
    tmp = destino + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        for fila in filas:
            f.write(json.dumps(fila, ensure_ascii=False, sort_keys=True) + "\n")
    os.replace(tmp, destino)
    return _nativo("dev-tabla", {"filas": filas, "gestion": gestion,
                                 "detalle": rel,
                                 "desde": fecha_desde.date().isoformat()
                                 if fecha_desde is not None else None})["texto"]


USO = ("Uso: relay observa <gestion>\n"
       "     relay observa devs <gestion> [--desde FECHA]\n"
       "     relay observa escapes <gestion>\n")


def main(argv: list[str]) -> int:
    """`observa <gestion>`, `observa devs <gestion> [--desde F]` u `observa escapes <gestion>`."""
    import sys
    modo = argv[0] if argv[:1] in (["devs"], ["escapes"]) else None
    resto, desde = (argv[1:] if modo else argv), None
    if modo == "devs" and "--desde" in resto:
        i = resto.index("--desde")
        if i + 1 >= len(resto):
            sys.stderr.write(USO); return 2
        desde, resto = resto[i + 1], resto[:i] + resto[i + 2:]
    if len(resto) != 1 or resto[0].startswith("-"):
        sys.stderr.write(USO); return 2
    try:
        if modo == "escapes":
            fijos = observa_escapes(_repo_dream())
            sin = sorted(f["sha"][:12] for f in fijos if f["pr"] == "sin atribuir")
            con = sum(1 for f in fijos if f["pr"] != "sin atribuir")
            sys.stdout.write(f"20 escapes: fixes={len(fijos)} (7 días) atribuidos={con} sin-atribuir={sin}\n")
        else:
            sys.stdout.write(observa_devs(resto[0], desde) if modo else observa(resto[0]))
    except (ValueError, OSError, subprocess.SubprocessError) as e:
        sys.stderr.write(f"observa: {e}\n"); return 1
    return 0


if __name__ == "__main__":
    import sys
    raise SystemExit(main(sys.argv[1:]))
