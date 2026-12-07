#!/usr/bin/env python3
"""`observa <gestion>`: tabla de mecanismos de observabilidad (OBSERVA).

Movimiento puro desde `scripts/dream.py` (OBSERVA-TABLA, post-116): las
funciones `observa_*` y `observa` vivían en `dream.py` y se movieron acá
sin cambios; en `dream.py` queda solo la fila de DESPACHO. Los ayudantes
genéricos (`_repo_dream`, `_parse_iso`, `_consciente`, `_filas_jsonl`,
`_p90`) viven en `firmas.py` (punto único DREAM-PODA, antes copiados acá
y en `dream.py`): se usan como `firmas._parse_iso(...)` (o alias de
módulo) para no tocar cada sitio de llamada.
"""

from __future__ import annotations

from core import paths as _paths
import datetime
import glob
import json
import os
import re
import statistics
import subprocess
from typing import NamedTuple

import core.signatures as firmas
import observe.pulse as pulso
import core.records as registros
from worktree.state import recibos as leer_recibos
from core.paths import queue_dir  # COLA-RUTA-EN-CORE: la ruta de la cola es capa 0

# PULSO-CONTRATO: la clasificación del gate vive solo en `pulso`; acá se
# importa para no romper los llamadores de `gates_resumen`/`observa_gates`.
from observe.pulse import _es_rojo_real, _NO_ROJO, _ROJOS_REALES  # noqa: F401

# DREAM-PODA: punto único en `firmas` (antes copiados acá y en `dream.py`).
_repo_dream = firmas._repo_dream
_parse_iso = firmas._parse_iso
_consciente = firmas._consciente
_filas_jsonl = firmas._filas_jsonl
_p90 = firmas._p90


# OBSERVA § (dueño, ticket OBSERVA): `dream.py observa <gestion>` calcula los
# indicadores de `observabilidad/MECANISMOS.md` desde los logs que ya
# existen. Solo mide: sin umbrales ni avisos. Un mecanismo sin fuente sale
# CIEGO con el nombre del log que falta. Los parsers de cada log viven acá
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


def gates_resumen(filas: list[dict]) -> dict:
    """Resumen del gate para el paquete: lee `gates.jsonl`, sin copiarlo.

    Rojos reales (excluye `cache`, `ok-incremental` y `rojo-sin-fix`), top
    de tests en `fallos`, rojos sin `fallos` y árboles con rojo y verde.
    """
    from collections import Counter
    rojos = [f for f in filas if _es_rojo_real(f)]
    top: Counter = Counter()
    sin = 0
    for f in rojos:
        fallos = f.get("fallos")
        if isinstance(fallos, list) and fallos:
            for t in fallos:
                top[str(t)[:160]] += 1
        else:
            sin += 1
    por_arbol: dict[str, dict] = {}
    for f in filas:
        arbol = f.get("tree") or f.get("arbol")
        if not arbol:
            continue
        g = por_arbol.setdefault(str(arbol), {"ok": 0, "rojo": 0})
        if _es_rojo_real(f):
            g["rojo"] += 1
        elif f.get("resultado") == "ok":
            g["ok"] += 1
    mixtos = sum(1 for g in por_arbol.values() if g["ok"] and g["rojo"])
    return {"rojos": len(rojos), "sin_fallos": sin,
            "top_fallos": [{"test": t, "n": n}
                           for t, n in top.most_common(5)],
            "arboles_mixtos": mixtos, "arboles": len(por_arbol)}


def observa_gates(filas: list[dict]) -> dict:
    """Gates desde `gates.jsonl`: volumen, duración, rojos, cola y avisos."""
    resumen = gates_resumen(filas)
    durs = sorted(f.get("duracion_s") for f in filas
                  if isinstance(f.get("duracion_s"), (int, float))
                  and not isinstance(f.get("duracion_s"), bool))
    cola = [f for f in filas if f.get("pr") is None]
    cola_durs = sorted(f.get("duracion_s") for f in cola
                       if isinstance(f.get("duracion_s"), (int, float))
                       and not isinstance(f.get("duracion_s"), bool))
    por_dia: dict[str, int] = {}
    for f in filas:
        por_dia[_dia(f.get("inicio"))] = por_dia.get(_dia(f.get("inicio")), 0) + 1
    sin_rep = sum(1 for f in filas if isinstance(f.get("avisos"), list)
                  and any("sin reporte" in str(a) for a in f["avisos"]))
    return {"n": len(filas),
            "ok": sum(1 for f in filas if f.get("resultado") == "ok"),
            "rojos": resumen["rojos"],
            "mediana_s": statistics.median(durs) if durs else None,
            "max_s": max(durs) if durs else None,
            "cola_n": len(cola),
            "cola_rojos": sum(1 for f in cola if _es_rojo_real(f)),
            "cola_mediana_s": (statistics.median(cola_durs)
                               if cola_durs else None),
            "sin_reporte": sin_rep, "por_dia": por_dia,
            "sin_fallos": resumen["sin_fallos"],
            "top_fallos": resumen["top_fallos"],
            "arboles_mixtos": resumen["arboles_mixtos"],
            "arboles": resumen["arboles"]}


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


def _por_dia(por_dia: dict) -> str:
    return ", ".join(f"{d}: {por_dia[d]}" for d in sorted(por_dia))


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
            "gates": observa_gates(gates),
            "wakes": observa_wakes(leer("wakes")),
            "wbloq": observa_wake_bloqueos(leer("wake-bloqueos")),
            "zombis": observa_zombis(leer("zombis")),
            "vig": observa_vigilante(leer("vigilante")),
            "entregas": observa_entregas(gestion)}


# --- Tabla única de indicadores -------------------------------------------
# Una sola declaración por indicador: número, clave del snapshot, nombre
# visible, registro del catálogo que lo alimenta y la función que lo calcula.
# `observa()` e `indicadores()` recorren ESTA MISMA tabla: no hay segunda
# lista de nombres ni texto CIEGO escrito a mano.

class _Ind(NamedTuple):
    num: int | None
    clave: str
    nombre: str
    registro: str | None
    calcular: object
    # MERGE-RECHAZO-FILA: fuente real de los datos, cuando no es la del catálogo
    # (14 lee rechazos de gates.jsonl, pero el catálogo sigue nombrando
    # aprobaciones.jsonl en el texto CIEGO de «falta»).
    fuente: str | None = None


def _c_segundo_plano(c):
    b = c["bloq"]
    return (b["segundo_plano"], b["segundo_plano"],
            f"bloqueos={b['segundo_plano']} ({_por_dia({d: v['segundo_plano'] for d, v in b['por_dia'].items()})}); solo-lectura={b['solo_lectura']} inbox.py={b['inbox_read']} (candidatos a falso positivo)")


def _c_guard_otras(c):
    b = c["bloq"]; reglas = ", ".join(f"{r}={b['por_regla'][r]}" for r in sorted(b["por_regla"]) if r != "segundo-plano") or "-"
    return (sum(v for k, v in b["por_regla"].items() if k != "segundo-plano"), b["no_parsean"], f"{reglas}; no-parsean={b['no_parsean']}")


def _c_gate(c):
    g = c["gates"]; cor = c["gates_ev"]
    cache = sum(1 for e in cor if pulso._clase_gate(e) == "cache"); top = ", ".join(f"{t['test'][:60]}={t['n']}" for t in g["top_fallos"][:3]) or "-"
    return (g["n"], cache, f"gates={g['n']} mediana_s={g['mediana_s']} max_s={g['max_s']} rojos={g['rojos']} (sin_fallos={g['sin_fallos']} top={top}); cache={cache}")


def _c_campo(n):
    """Clave derivada del resumen de gates (misma fila, sin segunda lista)."""
    return lambda c: (c["gates"][n], c["gates"]["n"], f"{n}={c['gates'][n]}")


def _c_vigilante(c):
    v = c["vig"]; return (v["destrabes"], v["destrabes"] + v["interrupciones"], f"destrabes={v['destrabes']} interrupciones={v['interrupciones']} ({_por_dia(v['por_dia'])})")


def _c_reap(c):
    ev = c["reap_ev"]; d = sorted(e["duracion_s"] for e in ev if isinstance(e.get("duracion_s"), (int, float)) and not isinstance(e.get("duracion_s"), bool)); return (len(ev), len(ev), f"reaps={len(ev)} mediana_s={statistics.median(d) if d else None}")


def _c_zombis(c):
    z = c["zombis"]; return (z["total"], z["reinicios"], f"max={_por_dia(z['max_dia'])} reinicios={z['reinicios']}")


def _c_wake(c):
    w, a, b = c["wakes"], c["ack"], c["wbloq"]
    pb = ", ".join(f"{k}={w['por_buzon'][k]}" for k in sorted(w["por_buzon"])) or "-"; ot = ", ".join(f"{k}={w['otras'][k]}" for k in sorted(w["otras"])) or "-"
    la = ", ".join(f"{k}={a[k]['mediana_s']:.0f}s" for k in sorted(a)) or "s/d"
    return (w["wakes"], w["wakes"], f"wakes={w['wakes']} lineas={w['lineas']} ({_por_dia(w['por_dia'])}); por-buzon: {pb}; otras: {ot}; bloqueados={(b['total'] if b else 0)}; ack-mediana-s: {la}")


def _c_ack(c):
    a = c["ack"]; m = statistics.median([x["mediana_s"] for x in a.values()]) if a else None; return (m, len(a), f"mediana_s={m}")


def _c_wbloq(c):
    w = c["wbloq"]; v = w["total"] if w is not None else None; return (v, v if v is not None else 0, f"bloqueados={v}")


def _c_merge_cola(c):
    g = c["gates"]; cor = pulso._corridas_gate(c["gates_ev"]); prs = {e.get("pr") for e in cor if e.get("pr") is not None}
    return (len(prs), len(prs), f"colas(pr nulo)={g['cola_n']} mediana_s={g['cola_mediana_s']}; suites-por-PR: {len(prs)} PRs, {len(cor)} suites")


def _c_politica(c):
    g = c["gates"]; return (g["sin_reporte"], g["n"], f"gates-sin-reporte={g['sin_reporte']} de {g['n']}")


def _c_sin_question(c):
    b = c["bloq"]; n = b["por_regla"].get("question", 0)
    return (n, len(b["por_dia"]), f"question={n} en {len(b['por_dia'])} días")


def _c_rojo_sin_fix(c):
    f = [e for e in c["gates_ev"] if e.get("etapa") == "rojo-sin-fix"]
    d = sum(1 for e in f if pulso._rojo_sin_fix_estado(e) == "detecta"); nd = sum(1 for e in f if pulso._rojo_sin_fix_estado(e) == "no-detecta")
    return (d if f else None, len(f), f"detecta={d} no-detecta={nd} de {len(f)}")


def _c_cola_rojos(c):
    g = c["gates"]; return (g["cola_rojos"], g["cola_n"], f"rojos-cola={g['cola_rojos']} de {g['cola_n']} colas (pr nulo)")


def _c_gate_rapido(c):
    cor = c["gates_ev"]; r = sum(1 for e in cor if pulso._clase_gate(e) == "incremental")
    return (r if cor else None, len(cor), f"incremental={r} de {len(cor)} corridas")


def _c_suite(c):
    g = c["gates"]; f = f"flaky: {g['arboles_mixtos']} árboles con rojo y verde de {g['arboles']}" if g["arboles"] else "flaky: CIEGO (las filas no traen el SHA del árbol)"; return (g["mediana_s"], g["n"], f"mediana_s={g['mediana_s']} max_s={g['max_s']}; {f}")


def _c_merge_al_dia(c):
    f = [e for e in c["gates_ev"] if e.get("etapa") == "main-post-merge" and e.get("sha")]
    return (len(f) if f else None, len(f), f"merges={len(f)}")


def _rechazos(c, palabras=()):
    """Rechazos de `mergear` (filas `mergear`/`rechazo`, antes `mergear-total`)."""
    return [e for e in c["gates_ev"]
            if ((e.get("etapa") == "mergear" and e.get("resultado") == "rechazo")
                or (e.get("etapa") == "mergear-total" and e.get("resultado") == "error"))
            and (not palabras or any(p in str(e.get("motivo") or "") for p in palabras))]


def _c_candados(c):
    """14 candados-neto: rechazos de `mergear` por motivo «candados»."""
    rechazos = _rechazos(c, ("candados",))
    n = len(rechazos)
    texto = f"candados={n} de {len(_rechazos(c))} rechazos de mergear"
    return (n if n else None, n, texto)


def _c_motivo(palabras):
    """Conteo de rechazos de `mergear` por categoría de `motivo`."""
    def calc(c):
        f = _rechazos(c, palabras)
        n = len(f)
        return (n if n else None, n,
                f"{'+'.join(palabras)}={n} de {len(_rechazos(c))} rechazos de mergear")
    return calc


def _c_cierre(c):
    e = c["entregas"]; return (e["total"], e["total"], f"recibos={e['total']} status={e['por_status'] or '-'} despliegue={e['por_despliegue'] or '-'} con-pr={e['con_pr']}")


def _c_tasa_devoluciones(c):
    ent = [e for e in c["gates_ev"] if e.get("etapa") == "entrega"]
    d = sum(1 for e in c["gates_ev"] if pulso._causa_devolucion(e))
    t = round(d / len(ent), 3) if ent else None
    return (t, len(ent), f"tasa={t} devoluciones={d} de {len(ent)} entregas")


def _c_lead_time(c):
    ini, fin = {}, {}
    for e in c["gates_ev"]:
        p = e.get("ticket") or e.get("id") or e.get("sha"); t = registros.epoch(e.get("inicio"))
        if p is not None and t is not None: (ini if e.get("etapa") == "entrega" else fin if e.get("etapa") == "main-post-merge" else {}).setdefault(p, t)
    l = [fin[p] - ini[p] for p in ini if p in fin and fin[p] >= ini[p]]; m = statistics.median(l) if l else None; return (m, len(l), f"mediana_s={m} de {len(l)} pedidos")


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


def _c_espera_decision_dueno(c):
    edades = _pendientes_espera(c["gestion"])
    p50 = statistics.median(edades) if edades else 0.0
    maxh = max(edades) if edades else 0.0
    return (p50, len(edades),
            f"p50={p50:.1f}h max={maxh:.1f}h de {len(edades)} pendientes")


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


def _c_lanzamientos_bloqueados(c):
    edades = _blocked_edades(c["gestion"])
    return (len(edades), len(edades),
            f"bloqueados={len(edades)} mas-viejo={max(edades) if edades else 0.0:.1f}h")


INDICADORES = (
    _Ind(1, "bloqueos_segundo_plano", "segundo-plano", "bloqueos", _c_segundo_plano), _Ind(2, "guard_otras_reglas", "guard-otras-reglas", "bloqueos", _c_guard_otras),
    _Ind(3, "gate_total", "gate", "gates", _c_gate),
    _Ind(6, "vigilante_destrabes", "vigilante", "vigilante", _c_vigilante), _Ind(7, "reap_sweep", "reap-sweep", "reap", _c_reap),
    _Ind(8, "zombis", "zombis", "zombis", _c_zombis), _Ind(9, "wake_total", "wake", "wakes", _c_wake),
    _Ind(11, "merge_cola", "merge-cola", "gates", _c_merge_cola), _Ind(12, "politica_tests", "politica-tests", "gates", _c_politica),
    _Ind(13, "sin_question", "sin-question", "bloqueos", _c_sin_question), _Ind(14, "candados_neto", "candados-neto", "aprobaciones", _c_candados, "gates"),
    _Ind(15, "rojo_sin_fix", "rojo-sin-fix", "gates", _c_rojo_sin_fix), _Ind(16, "cola_rojos", "cola-rojos", "gates", _c_cola_rojos),
    _Ind(17, "gate_rapido", "gate-rapido", "gates", _c_gate_rapido), _Ind(18, "suite_mediana_s", "suite", "gates", _c_suite),
    _Ind(22, "merge_al_dia", "merge-al-dia", "gates", _c_merge_al_dia),
    _Ind(23, "conflictos_merge", "conflictos", "gates", _c_motivo(("conflicto", "solapamiento"))),
    _Ind(24, "head_exacto", "head-exacto", "gates", _c_motivo(("head", "sin-gate"))), _Ind(25, "cola_en_curso", "cola-en-curso", "gates", _c_motivo(("cola",))),
    _Ind(26, "tope_merge", "tope-merge", "gates", _c_motivo(("tope",))), _Ind(27, "cierre", "cierre", None, _c_cierre),
    _Ind(None, "tasa_devoluciones", "tasa-devoluciones", "gates", _c_tasa_devoluciones),
    _Ind(None, "lead_time_pending_merged", "lead-time-pending-merged", "gates", _c_lead_time),
    _Ind(None, "gate_rojos", "gate-rojos", "gates", _c_campo("rojos")), _Ind(None, "gate_mediana_s", "gate-mediana-s", "gates", _c_campo("mediana_s")),
    _Ind(None, "gate_max_s", "gate-max-s", "gates", _c_campo("max_s")), _Ind(None, "ack_mediana_s", "ack-mediana-s", "wakes", _c_ack),
    _Ind(None, "wake_bloqueados", "wake-bloqueados", "wake-bloqueos", _c_wbloq),
    # D9: los dos indicadores que sí tienen fuente se alimentan; los otros
    # tres nombres se borran (sin renumerar).
    _Ind(None, "espera_decision_dueno", "espera-decision-dueno", None, _c_espera_decision_dueno),
    _Ind(None, "lanzamientos_bloqueados", "lanzamientos-bloqueados", None, _c_lanzamientos_bloqueados),
)

def _sin_fuente(gestion, ind):
    """¿Faltan todas las fuentes del indicador? (`registro` y su `fuente` real)."""
    fuentes = [nombre for nombre in (ind.registro, ind.fuente) if nombre]
    return bool(fuentes) and all(_ausente(gestion, nombre) for nombre in fuentes)


def _texto_ciego(ind, sin_datos=False):
    """Texto CIEGO generado desde el catálogo, nunca escrito a mano.

    Con `'falta'` nombra el registro del catálogo; con `'sin datos en'` nombra
    la fuente real de la que no hay filas (MERGE-RECHAZO-FILA: el 14 lee
    gates.jsonl, no el aprobaciones.jsonl que ya existe).
    """
    nombre_registro = (ind.fuente if sin_datos and ind.fuente else ind.registro)
    ruta = (registros.REGISTROS[nombre_registro].ruta
            if nombre_registro in registros.REGISTROS else "sin registro")
    nombre = f"{ind.num} {ind.nombre}" if ind.num is not None else ind.nombre
    return f"{nombre}: CIEGO ({'sin datos en' if sin_datos else 'falta'} {ruta})"


def observa(gestion):
    """Tabla de mecanismos con fuente + ciegos (solo mide, sale 0)."""
    c = _contexto(gestion)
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
    for ind in INDICADORES:
        if ind.num is None:
            continue
        if ind.calcular is None or _sin_fuente(gestion, ind):
            L.append(_texto_ciego(ind))
        else:
            valor, _, texto = ind.calcular(c)
            L.append(f"{ind.num} {ind.nombre}: {texto}" if valor is not None
                     else _texto_ciego(ind, sin_datos=True))
    return "\n".join(L) + "\n"


def indicadores(gestion):
    """Snapshot estructurado; una fuente ausente se representa como ciega."""
    c = _contexto(gestion)
    snap = {}
    for ind in INDICADORES:
        if ind.calcular is None or _sin_fuente(gestion, ind):
            valor, n = None, 0
        else:
            valor, n, _ = ind.calcular(c)
        snap[ind.clave] = {"valor": valor, "n": n, "ciego": valor is None}
    return snap


# DEV-TOKENS (R5): `observa_devs` vive en `scripts/observa_devs.py` (módulo
# propio, sin excepción en la lista); acá solo se despacha por reexportación.
from observe.observe_devs import observa_devs  # noqa: E402,F401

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
